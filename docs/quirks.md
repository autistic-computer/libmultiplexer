# tmux quirks

A quirk is a tmux behavior that looks wrong: a crash, a hang, an answer that depends on memory tmux
has already freed, or a result nobody would ask for. This page lists the 159 quirks found by
tmuxspec, a Lean model of tmux, and what the library does about each one.

Each quirk has a replay: commands that show it on a real tmux. The replays were run on tmux 3.8a at
commit `f07aba2f99e150d262f28844c2ccd6a8a34fb809`. The list is the model's registry at commit
`f404442cee2211258a80c4363b226cccfc12a076`, last changed on 2026-12-19. None of the quirks has been
reported upstream yet. Upstream has fixed 3 more since they were found. Those are under
[fixed upstream](#fixed-upstream) and in no count.

- [Counts](#counts)
- Quirks by area: [layout](#layout), [parse](#parse), [find](#find), [options](#options), [format](#format), [env](#env), [buffers](#buffers), [keys](#keys), [server](#server)
- [Fixed upstream](#fixed-upstream)
- [Reading a replay](#reading-a-replay)
- [Replays](#replays)
- [Harness rules](#harness-rules)
- [Differences the library records on its own](#differences-the-library-records-on-its-own)

## Counts

| Area | Quirks | Same as tmux | Fixed | Not covered |
| --- | ---: | ---: | ---: | ---: |
| [layout](#layout) | 25 | 12 | 13 | 0 |
| [parse](#parse) | 13 | 8 | 5 | 0 |
| [find](#find) | 18 | 14 | 4 | 0 |
| [options](#options) | 24 | 19 | 5 | 0 |
| [format](#format) | 19 | 17 | 2 | 0 |
| [env](#env) | 5 | 4 | 1 | 0 |
| [buffers](#buffers) | 6 | 6 | 0 | 0 |
| [keys](#keys) | 7 | 4 | 3 | 0 |
| [server](#server) | 42 | 15 | 24 | 3 |
| all | 159 | 99 | 57 | 3 |

What the library does with a quirk:

| Library | Quirks | Means |
| --- | ---: | --- |
| same as tmux | 99 | The library keeps the behavior and answers as tmux does. |
| fixed | 57 | The library answers differently on purpose. A record under `conformance/` holds the commands, tmux's answer and the library's. |
| not covered | 3 | Nothing is settled yet: the fix is decided and has no record, the quirk needs a part the library does not have, or no decision is written down. |

What the model does with a quirk:

| Model | Quirks | Means |
| --- | ---: | --- |
| `reproduce` | 132 | The model returns what tmux returns, wrong or not. |
| `undefined` | 14 | tmux's result comes from wrapped unsigned arithmetic, ends the server, reads uninitialised memory, or reaches a state the model's snapshot cannot hold. The model leaves the outcome undefined. |
| `outside` | 13 | The behaviour uses a feature outside the model, so the model executable answers outside. |

The model's harness also skips 4 cases by rule. 2 of those rules cover a tmux bug that has no quirk
of its own. They are under [harness rules](#harness-rules). The model's audit of its own reading of
tmux's source, and its list of inputs it declines, describe gaps in the model and not in tmux, so
they are left out.

The library also records 105 differences that no quirk names: 34 more tmux behaviors it changes and
71 limits it has and tmux lacks. They are in the
[last section](#differences-the-library-records-on-its-own).

## layout

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`layout.full-split-zero-rows`](#layoutfull-split-zero-rows) | A full-width split can leave a pane with zero rows | `layout_new_pane_size`<br>`layout_set_size_check` | `reproduce` | fixed: `error "no space for a new pane"; layout unchanged (%0 0,0 10x1; %3 0,2 10x1; %2 11,0 9x3; %1 0,4 20x1)` | no |
| [`layout.zoomed-full-split-zero-rows`](#layoutzoomed-full-split-zero-rows) | A zoomed full split retains zero rows in the saved layout | `layout_resize_child_cells`<br>`window_zoom` | `reproduce` | fixed: `error "no space for a new pane"; layout unchanged and not zoomed (%0 0,0 10x1; %3 0,2 10x1; %2 11,0 9x3; %1 0,4 20x1)` | no |
| [`layout.border-status-minimum-even-vertical`](#layoutborder-status-minimum-even-vertical) | Even-vertical can skip spreading when the status row leaves insufficient space | `layout_set_even`<br>`layout_spread_cell` | `reproduce` | fixed: `20x4 %0 0,1 20x1; 20x4 %1 0,3 20x1` | no |
| [`layout.full-split-server-exit`](#layoutfull-split-server-exit) | A full-width split can end the server | `layout_resize_child_cells` | `undefined` | fixed: `error "no space for a new pane"; layout unchanged (%0 0,0 10x1; %4 0,2 10x1; %3 0,4 10x1; %2 11,0 9x5; %1 0,6 20x1)` | no |
| [`layout.split-before-oversize`](#layoutsplit-before-oversize) | split-window -b -l larger than the pane gives one cell | `layout_split_sizes` | `reproduce` | same as tmux | no |
| [`layout.requested-size-reapplied`](#layoutrequested-size-reapplied) | A requested window size is applied again after later commands | `resize_window`<br>`layout_resize` | `reproduce` | same as tmux | no |
| [`layout.tiled-narrow-rows`](#layouttiled-narrow-rows) | The tiled preset in a one-column window leaves rows narrower than the window | `layout_set_tiled` | `reproduce` | fixed: `error "not enough space for layout"; layout unchanged (1x5 %0 0,0 1x1; %2 0,2 1x1; %1 0,4 1x1)` | no |
| [`layout.tiled-narrow-server-exit`](#layouttiled-narrow-server-exit) | The tiled preset with seven panes in a one-column window ends the server | `layout_set_tiled` | `undefined` | fixed: `error "not enough space for layout"; layout unchanged (1x13 with seven 1x1 panes)` | no |
| [`layout.spread-squeezes-nested-split`](#layoutspread-squeezes-nested-split) | Spread can shrink a nested split below what its panes can give, leaving a pane outside the window | `layout_spread_cell`<br>`layout_resize_adjust` | `reproduce` | fixed: `12x5 %0 0,0 4x5; 12x5 %1 5,0 1x2; 12x5 %5 7,0 1x2; 12x5 %4 9,0 1x2; 12x5 %3 11,0 1x2; 12x5 %2 5,3 7x2` | no |
| [`layout.main-pane-height-zero`](#layoutmain-pane-height-zero) | main-pane-height 0 gives the main pane zero rows | `layout_set_main_h` | `reproduce` | fixed: `3x5 %0 0,0 3x1; 3x5 %1 0,2 3x3` | no |
| [`layout.string-single-child`](#layoutstring-single-child) | A layout string can install a split with a single child | `layout_parse`<br>`layout_construct_v1` | `reproduce` | same as tmux | no |
| [`layout.string-empty-branch-server-exit`](#layoutstring-empty-branch-server-exit) | A layout string with more cells than panes can end the server | `layout_parse`<br>`layout_find_bottomright` | `undefined` | fixed: `error "invalid layout"; layout unchanged (80x24 %0 0,0 80x24)` | no |
| [`layout.json-active-on-last-stack`](#layoutjson-active-on-last-stack) | A JSON layout without a puts the active pane on its own last-pane stack | `layout_parse_apply_ctx`<br>`layout_append_v2`<br>`cmd_select_pane_exec` | `reproduce` | fixed: `%1 {"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":40,"h":25,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}}` | no |
| [`layout.json-false-active-hides-last`](#layoutjson-false-active-hides-last) | Setting a to false suppresses both validation and recording of l on that pane | `layout_parse_json_layout` | `reproduce` | same as tmux | no |
| [`layout.json-escaped-keys-raw`](#layoutjson-escaped-keys-raw) | JSON escapes are validated but never decoded, so escaped keys neither match nor collide | `json_tokenize_value`<br>`json_node_cmp`<br>`layout_parse_json_layout` | `reproduce` | same as tmux | no |
| [`layout.json-root-repair-off-by-one`](#layoutjson-root-repair-off-by-one) | Root size repair skips a split whose width and height are both one cell too large | `layout_parse`<br>`layout_check` | `reproduce` | same as tmux | no |
| [`layout.json-trim-exceeds-maximum`](#layoutjson-trim-exceeds-maximum) | Trimming excess JSON cells can grow a window past 10000 columns so its own dump is rejected | `layout_parse`<br>`layout_destroy_cell`<br>`layout_parse_json_layout` | `reproduce` | fixed: `error "invalid width 20001"; layout unchanged (80x24 %0 0,0 80x24)` | no |
| [`layout.json-v1-unary-unroundtrippable`](#layoutjson-v1-unary-unroundtrippable) | A unary split installed by a classic string dumps as JSON that select-layout rejects | `layout_construct_v1`<br>`layout_append_v2`<br>`layout_parse_json_layout` | `reproduce` | same as tmux | no |
| [`layout.json-index-is-rank-id-ignored`](#layoutjson-index-is-rank-id-ignored) | Pane IDs in JSON are ignored and i assigns cells by relative rank without reordering panes | `layout_parse_json_layout`<br>`layout_assign_from_ctx`<br>`layout_fix_offsets` | `reproduce` | same as tmux | no |
| [`layout.json-no-active-clears-last`](#layoutjson-no-active-clears-last) | A JSON layout omitting a and l keeps the active pane but empties the last-pane stack | `layout_parse_apply_ctx` | `reproduce` | same as tmux | no |
| [`layout.json-unzooms-on-error`](#layoutjson-unzooms-on-error) | A rejected JSON select-layout still unzooms a zoomed window | `cmd_select_layout_exec` | `outside` | fixed: `error "tokenization error: bad}"; window stays zoomed (1 {"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":39,"h":24,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}})` | no |
| [`layout.json-trim-checks-before-drop`](#layoutjson-trim-checks-before-drop) | Duplicate marks in trimmed cells still fail, while a sole active mark in a trimmed cell is dropped | `layout_construct`<br>`layout_parse`<br>`layout_parse_apply_ctx` | `reproduce` | same as tmux | no |
| [`layout.json-form-feed-leading-only`](#layoutjson-form-feed-leading-only) | A leading form feed dispatches to JSON while a form feed inside the JSON fails tokenization | `layout_construct`<br>`json_tokenize_input` | `reproduce` | same as tmux | no |
| [`layout.json-empty-string-and-null-rejected`](#layoutjson-empty-string-and-null-rejected) | Empty strings, null, floats and non-object arrays fail even on ignored unknown keys | `json_parse_string`<br>`json_parse_boolean`<br>`json_parse_array`<br>`json_parse_number` | `reproduce` | same as tmux | no |
| [`layout.retile-narrow-neighbour`](#layoutretile-narrow-neighbour) | Retiling a floating pane can shrink a nested tiled neighbour below its minimum span | `layout_retile_floating_pane`<br>`layout_split_check_space`<br>`layout_resize_set_size` | `reproduce` | fixed: `error "no space for a new pane"; layout unchanged (%0 0,0 1x2; %3 0,3 1x2; %2 2,0 1x5; %1 floating 4,2 1x1)` | no |

## parse

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`parse.assignment-after-semicolon`](#parseassignment-after-semicolon) | A bare assignment after a semicolon discards earlier commands | `commands` | `reproduce` | same as tmux | no |
| [`parse.escaped-nul-truncates`](#parseescaped-nul-truncates) | An escaped NUL byte cuts off the rest of the word | `yylex_token_escape`<br>`yylex_token` | `reproduce` | fixed: `send-keys a\000\377b` | no |
| [`parse.byte-ff-as-eof`](#parsebyte-ff-as-eof) | A 0xff byte in a string is read as end of input | `yylex_getc1` | `reproduce` | fixed: error `command display-message: too many arguments (need at most 1)` | no |
| [`parse.unicode-above-max`](#parseunicode-above-max) | \\U accepts code points beyond Unicode | `yylex_token_escape` | `reproduce` | fixed: error `invalid \U argument` | no |
| [`parse.unterminated-quote`](#parseunterminated-quote) | A quote left open at the end of the input is accepted | `yylex_token` | `reproduce` | same as tmux | no |
| [`parse.repeated-optional-flag`](#parserepeated-optional-flag) | A repeated optional-value flag drops its argument when printed | `args_parse_flag_argument`<br>`args_print` | `reproduce` | same as tmux | no |
| [`parse.print-drops-double-dash`](#parseprint-drops-double-dash) | Printing a command drops -- before a dash-leading positional argument | `args_print` | `reproduce` | same as tmux | no |
| [`parse.elif-assignment-after-match`](#parseelif-assignment-after-match) | Assignments in %elif and %else run even after an earlier %if matched | `if_elif`<br>`if_else`<br>`assignment` | `reproduce` | same as tmux | no |
| [`parse.single-quote-vis-escape`](#parsesingle-quote-vis-escape) | Single-quoted output backslash-escapes characters that single quotes keep literal | `args_escape`<br>`utf8_stravis` | `reproduce` | same as tmux | no |
| [`parse.alias-disables-block-aliases`](#parsealias-disables-block-aliases) | Expanding a command-alias disables configured aliases inside its block arguments | `cmd_parse_expand_alias`<br>`cmd_parse_build_command` | `reproduce` | same as tmux | no |
| [`parse.nul-ends-percent-keyword`](#parsenul-ends-percent-keyword) | A NUL byte in a sourced file ends a % keyword and leaves an empty condition | `yylex_get_word`<br>`yylex` | `reproduce` | fixed: `-:2: syntax error` | no |
| [`parse.nul-protects-quoted-hash`](#parsenul-protects-quoted-hash) | A NUL byte after # in a multiline quoted string suppresses comment stripping and truncates the word | `yylex_token` | `reproduce` | fixed: `-:3: display-message a\n\nb` | no |
| [`parse.plain-assign-clears-hidden`](#parseplain-assign-clears-hidden) | A plain assignment to a hidden variable clears its hidden mark | `assignment`<br>`environ_put`<br>`environ_set` | `reproduce` | same as tmux | no |

## find

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`find.active-session-unset`](#findactive-session-unset) | @, {active} and {current} from an attached client leave the session unset | `cmd_find_target`<br>`cmd_display_message_exec` | `reproduce` | fixed: `$0\|@0\|0\|%0` | no |
| [`find.active-server-exit`](#findactive-server-exit) | Passing @, {active} or {current} to a session-type command from an attached client ends the server | `cmd_find_target`<br>`cmd_list_windows_exec`<br>`sort_get_winlinks_session` | `undefined` | fixed: `$0` | no |
| [`find.tmux-pane-uses-current`](#findtmux-pane-uses-current) | TMUX_PANE selects only the session, so an empty target resolves its current window and active pane | `cmd_find_inside_pane`<br>`cmd_find_from_client` | `reproduce` | same as tmux | no |
| [`find.pane-exact-literal`](#findpane-exact-literal) | A bare =name is not stripped as an exact-match prefix on a pane-type target | `cmd_find_target`<br>`cmd_find_get_pane` | `reproduce` | same as tmux | no |
| [`find.bare-dollar-session-id`](#findbare-dollar-session-id) | A bare \$ is parsed as a session id instead of the highest-index window token | `cmd_find_target`<br>`cmd_find_get_session` | `reproduce` | same as tmux | no |
| [`find.double-link-ambiguous`](#finddouble-link-ambiguous) | A window linked twice into one session makes its own exact name ambiguous | `cmd_find_get_window_with_session` | `reproduce` | same as tmux | no |
| [`find.exact-index-beats-name`](#findexact-index-beats-name) | A numeric window name loses to the window at that index, even in exact mode | `cmd_find_get_window_with_session` | `reproduce` | same as tmux | no |
| [`find.pane-target-fallback`](#findpane-target-fallback) | A bare pane-type target that names no pane falls back to a window and then to a session | `cmd_find_get_pane`<br>`cmd_find_get_window` | `reproduce` | same as tmux | no |
| [`find.link-window-breaks-mark`](#findlink-window-breaks-mark) | link-window on the marked window leaves a mark that no longer validates | `server_link_window`<br>`server_check_marked`<br>`cmd_find_valid_state` | `undefined` | fixed: `$0:0:@0` | no |
| [`find.large-offset-linear`](#findlarge-offset-linear) | A large +N window offset is walked one step at a time up to INT_MAX | `cmd_find_get_window_with_session`<br>`winlink_next_by_number` | `reproduce` | same as tmux | no |
| [`find.quiet-exits-zero`](#findquiet-exits-zero) | A quiet lookup failure such as move-window -r -t nosuch exits 0 with nothing printed | `cmd_move_window_exec`<br>`cmd_find_target`<br>`cmdq_error` | `reproduce` | same as tmux | no |
| [`find.fnmatch-utf8-bytes`](#findfnmatch-utf8-bytes) | Pattern ?? matches a session named by one two-byte UTF-8 character | `cmd_find_get_session`<br>`fnmatch` | `reproduce` | same as tmux | no |
| [`find.fnmatch-range-limit`](#findfnmatch-range-limit) | A bracket range in a pattern skips characters above U+00FF under tmux's locale | `cmd_find_get_session`<br>`fnmatch` | `reproduce` | same as tmux | no |
| [`find.position-top-border`](#findposition-top-border) | A position word on a border row picks the lower pane when pane-border-status is top | `window_find_string`<br>`window_get_active_at` | `reproduce` | same as tmux | no |
| [`find.canfail-partial-state`](#findcanfail-partial-state) | A failed CMD_FIND_CANFAIL lookup leaves partial state that display-message pairs with a foreign pane | `cmd_find_target`<br>`cmd_find_get_pane_with_window`<br>`cmd_display_message_exec` | `reproduce` | fixed: `$0\|@1\|1\|%1` | no |
| [`find.exact-window-maps-alias`](#findexact-window-maps-alias) | Exact window mode still expands special aliases such as {last} before exact lookup | `cmd_find_target`<br>`cmd_find_map_table`<br>`cmd_find_get_window_with_session` | `reproduce` | same as tmux | no |
| [`find.exact-window-session-prefix`](#findexact-window-session-prefix) | A bare =name on a window target still falls back to non-exact session prefix matching | `cmd_find_target`<br>`cmd_find_get_window`<br>`cmd_find_get_session` | `reproduce` | same as tmux | no |
| [`find.double-sign-offset`](#finddouble-sign-offset) | Window offsets accept a second sign such as ++2 because the suffix is parsed with strtonum | `cmd_find_get_window_with_session`<br>`strtonum` | `reproduce` | same as tmux | no |

## options

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`options.builtin-scope-flags`](#optionsbuiltin-scope-flags) | Built-in options silently ignore -s, -w, set-window-option and non-pane -p, and -gp picks the pane over -g | `options_scope_from_name` | `reproduce` | same as tmux | no |
| [`options.failed-string-local`](#optionsfailed-string-local) | A failed validation check on a string option leaves a new local entry on a child tree | `options_from_string`<br>`options_set_string` | `reproduce` | fixed: prints nothing | no |
| [`options.failed-array-prefix`](#optionsfailed-array-prefix) | A failed whole-array assignment leaves the array cleared with the valid items before the failing one | `cmd_set_option_exec`<br>`options_array_clear`<br>`options_array_assign` | `reproduce` | fixed: `pane-colours[0] green` | no |
| [`options.append-unset-local`](#optionsappend-unset-local) | set-option -a on an unset local option ignores the inherited value | `options_set_string`<br>`options_get_only` | `reproduce` | same as tmux | no |
| [`options.malformed-key-uninit`](#optionsmalformed-key-uninit) | A malformed array key reads an uninitialised ambiguous flag and can print either ambiguous option or invalid option | `options_match`<br>`options_parse`<br>`cmd_set_option_exec` | `undefined` | fixed: error `invalid option: user-keys[]` | no |
| [`options.unset-panes-exit`](#optionsunset-panes-exit) | set-option -U on a window scope with an unresolved target or no session ends the server | `cmd_set_option_exec`<br>`options_scope_from_name`<br>`options_scope_from_flags` | `undefined` | fixed: error `no such window: @999` | no |
| [`options.user1000-truncated`](#optionsuser1000-truncated) | Key User1000 is accepted and printed truncated as User100 | `key_string_search_table`<br>`key_string_lookup_key` | `reproduce` | fixed: `User1000` | no |
| [`options.gray50-rounds-down`](#optionsgray50-rounds-down) | Colour gray50 rounds down to #7f7f7f instead of #808080 | `colour_byname`<br>`colour_tostring` | `reproduce` | same as tmux | no |
| [`options.default-size-glob`](#optionsdefault-size-glob) | default-size checks only the glob \[0-9]\*x\[0-9]\* and accepts values such as 0foox0bar | `options_from_string_check`<br>`fnmatch` | `reproduce` | same as tmux | no |
| [`options.default-shell-dir`](#optionsdefault-shell-dir) | default-shell accepts an executable directory such as /tmp | `options_from_string_check`<br>`checkshell` | `reproduce` | same as tmux | no |
| [`options.show-colour-hash`](#optionsshow-colour-hash) | show-options prints #rrggbb colour options unquoted, so reparsing treats # as a comment | `cmd_show_options_print`<br>`options_is_string`<br>`colour_tostring` | `reproduce` | same as tmux | no |
| [`options.show-command-semi`](#optionsshow-command-semi) | show-options prints command options unquoted, so a semicolon in the value splits commands on reparse | `cmd_show_options_print`<br>`options_is_string`<br>`options_value_to_string` | `reproduce` | same as tmux | no |
| [`options.unset-panes-with-o`](#optionsunset-panes-with-o) | set-option -Uo fails with already set on a set option, whereas -uo succeeds | `cmd_set_option_exec` | `reproduce` | same as tmux | no |
| [`options.show-scalar-index`](#optionsshow-scalar-index) | show-options accepts an array subscript on a scalar option and prints it with the normalised key | `cmd_show_options_exec`<br>`cmd_show_options_print`<br>`options_to_string` | `reproduce` | same as tmux | no |
| [`options.empty-array-star`](#optionsempty-array-star) | An inherited empty array prints without \* on single-option show-options -A and with \* in a full -A listing | `cmd_show_options_exec`<br>`cmd_show_options_all`<br>`cmd_show_options_print` | `reproduce` | same as tmux | no |
| [`options.hex-key-unicode`](#optionshex-key-unicode) | Hex ASCII key 0x20 encodes as a Unicode key and prints as a raw space instead of Space | `key_string_lookup_string`<br>`key_string_lookup_key` | `outside` | same as tmux | no |
| [`options.caret-key-lower`](#optionscaret-key-lower) | Short ^A key syntax lowercases letters to C-a, unlike C-A | `key_string_lookup_string` | `reproduce` | same as tmux | no |
| [`options.show-all-user-skip`](#optionsshow-all-user-skip) | Full show-options -A omits inherited @ user options even though single-option -A prints them with \* | `cmd_show_options_all`<br>`cmd_show_options_exec` | `reproduce` | same as tmux | no |
| [`options.show-missing-key`](#optionsshow-missing-key) | show-options on a missing array key exits 0 and prints a trailing space for colour arrays or '' for string arrays | `cmd_show_options_print`<br>`options_to_string` | `reproduce` | same as tmux | no |
| [`options.style-unknown-range`](#optionsstyle-unknown-range) | style_parse accepts unknown range= kinds such as range=unknown\|stuff | `style_parse` | `reproduce` | same as tmux | no |
| [`options.style-format-skip`](#optionsstyle-format-skip) | Any #{ substring in a style or colour option bypasses validation completely | `options_from_string_check` | `reproduce` | same as tmux | no |
| [`options.monitor-target-junk`](#optionsmonitor-target-junk) | set-hook -B accepts trailing garbage after a pane or window id in its target field | `monitor_parse`<br>`cmd_set_hook_monitor_exec`<br>`cmd_show_hooks_print_monitor` | `outside` | same as tmux | no |
| [`options.choice-omit-local`](#optionschoice-omit-local) | Omitting the value on a choice option at index 2 or higher writes a local copy of the inherited choice | `options_from_string_choice`<br>`options_set_number` | `reproduce` | same as tmux | no |
| [`options.user-hook-hidden`](#optionsuser-hook-hidden) | Registering @name with set-hook permanently hides any @name option on every tree from show-options without -H | `hooks_add_event`<br>`hooks_is_event`<br>`cmd_show_options_all` | `reproduce` | same as tmux | no |

## format

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`format.display-message-strftime-prepass`](#formatdisplay-message-strftime-prepass) | display-message -p runs strftime before scanning formats, collapsing %% even inside #{l:...} | `cmd_display_message_exec`<br>`format_expand_time`<br>`format_expand1` | `outside` | same as tmux | no |
| [`format.reentrant-loop-static-array`](#formatreentrant-loop-static-array) | Nesting a same-kind loop overwrites sort.c's static array and corrupts the outer iteration | `format_loop_windows`<br>`sort_get_winlinks_session` | `outside` | fixed: `0(10) 1(10) ` | no |
| [`format.chained-loop-shared-sort`](#formatchained-loop-shared-sort) | Chained loop modifiers share one sort_crit, letting another loop's sort flags sort the winner | `format_replace`<br>`format_loop_panes`<br>`sort_get_panes_window` | `reproduce` | same as tmux | no |
| [`format.trim-odd-hashes-marker`](#formattrim-odd-hashes-marker) | Left truncation rewrites odd hash runs to even runs and appends the marker without truncating | `format_replace`<br>`format_trim_left`<br>`format_leading_hashes` | `reproduce` | same as tmux | no |
| [`format.trim-detaches-combining-mark`](#formattrim-detaches-combining-mark) | Truncation separates zero-width combining marks from their base character | `format_trim_left`<br>`format_trim_right` | `outside` | same as tmux | no |
| [`format.bad-utf8-width-trim-asymmetry`](#formatbad-utf8-width-trim-asymmetry) | Invalid UTF-8 is consumed differently by format_width, format_trim_left and format_trim_right | `format_width`<br>`format_trim_left`<br>`format_trim_right` | `outside` | same as tmux | no |
| [`format.pad-counts-style-bytes`](#formatpad-counts-style-bytes) | Padding p measures raw byte width including #\[...] style escapes while w and = ignore them | `format_replace`<br>`utf8_padcstr`<br>`utf8_cstrwidth` | `reproduce` | same as tmux | no |
| [`format.unclosed-style-zero-width`](#formatunclosed-style-zero-width) | An unclosed #\[ collapses format_width to zero and prevents right truncation | `format_width`<br>`format_trim_left`<br>`format_trim_right` | `reproduce` | same as tmux | no |
| [`format.arithmetic-negative-precision`](#formatarithmetic-negative-precision) | Arithmetic e accepts negative precision and emits six decimal places even in integer mode | `format_replace_expression` | `reproduce` | same as tmux | no |
| [`format.arithmetic-epsilon-gap`](#formatarithmetic-epsilon-gap) | Floating-point e/== and e/!= both return 0.00 when the operands differ by exactly 1e-9 | `format_replace_expression` | `outside` | same as tmux | no |
| [`format.arithmetic-div-by-zero`](#formatarithmetic-div-by-zero) | Arithmetic e does not guard division by zero, printing inf, -nan, or INT64_MIN | `format_replace_expression` | `outside` | same as tmux | no |
| [`format.strip-drops-hashes-and-trailing`](#formatstrip-drops-hashes-and-trailing) | format_strip on t/f strips every # in a run before a delimiter and strips a trailing # | `format_strip`<br>`format_replace` | `outside` | fixed: `2024,01#` | no |
| [`format.literal-escaped-close-truncates`](#formatliteral-escaped-close-truncates) | A trailing # before } in #{l:...} escapes the closing brace and truncates the outer scan | `format_skip1`<br>`format_expand1` | `reproduce` | same as tmux | no |
| [`format.modifier-args-expand-before-rollback`](#formatmodifier-args-expand-before-rollback) | An unknown modifier rolls back the prefix and falls back to inner-template expansion | `format_build_modifiers`<br>`format_replace` | `reproduce` | same as tmux | no |
| [`format.regsub-zero-length-skips-start`](#formatregsub-zero-length-skips-start) | s substitution skips a zero-length match at offset 0 but matches the empty end of string | `regsub`<br>`format_sub` | `outside` | same as tmux | no |
| [`format.style-default-keeps-align`](#formatstyle-default-keeps-align) | #\[default] resets colours and attributes but preserves align=, unlike #\[noalign] | `style_parse`<br>`fuzzy_scan`<br>`fuzzy_match` | `reproduce` | same as tmux | no |
| [`format.conditional-self-expansion-false`](#formatconditional-self-expansion-false) | A conditional treats an expanded condition as false when its output equals the condition text | `format_replace` | `reproduce` | same as tmux | no |
| [`format.inner-template-skips-lookup-mods`](#formatinner-template-skips-lookup-mods) | Lookup modifiers b, d, q and t are silently ignored when the body contains #{ | `format_replace` | `reproduce` | same as tmux | no |
| [`format.literal-unescape-brace-depth`](#formatliteral-unescape-brace-depth) | format_unescape decrements brace depth on #} inside nested #{...} and unescapes later escapes | `format_unescape` | `reproduce` | same as tmux | no |

## env

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`env.show-g-rejects-missing-t`](#envshow-g-rejects-missing-t) | show-environment -g fails when -t names a missing session, whereas set-environment -g ignores -t | `cmd_show_environment_exec`<br>`cmd_set_environment_exec` | `reproduce` | same as tmux | no |
| [`env.setenv-g-at-writes-and-fails`](#envsetenv-g-at-writes-and-fails) | set-environment -g -t @ without a client reports no current client yet still writes the global variable and exits 1 | `cmd_find_target`<br>`cmd_set_environment_exec`<br>`cmdq_error` | `outside` | fixed: error `no current client` | no |
| [`env.setenv-h-r-preserves-hidden`](#envsetenv-h-r-preserves-hidden) | set-environment -hr leaves a new removed entry visible, while -r keeps an existing hidden entry hidden | `cmd_set_environment_exec`<br>`environ_clear` | `reproduce` | same as tmux | no |
| [`env.show-wrong-visibility-silent`](#envshow-wrong-visibility-silent) | show-environment on a named variable with the wrong -h flag exits 0 with no output | `cmd_show_environment_exec`<br>`cmd_show_environment_print` | `reproduce` | same as tmux | no |
| [`env.update-unmatched-wildcard-clear`](#envupdate-unmatched-wildcard-clear) | An unmatched wildcard in update-environment inserts a literal wildcard tombstone into the session environment | `environ_update`<br>`environ_clear` | `reproduce` | same as tmux | no |

## buffers

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`buffers.clean-name-doubles-backslash`](#buffersclean-name-doubles-backslash) | Setting a buffer with a backslash in its name stores doubled backslashes, breaking lookup by the original name | `paste_set`<br>`clean_name`<br>`utf8_stravis` | `reproduce` | same as tmux | no |
| [`buffers.empty-data-skips-validation`](#buffersempty-data-skips-validation) | set-buffer with empty data succeeds silently even with an empty buffer name | `cmd_set_buffer_exec`<br>`paste_set` | `reproduce` | same as tmux | no |
| [`buffers.list-r-without-O-inert`](#bufferslist-r-without-o-inert) | list-buffers -r without -O leaves the buffer order unchanged | `cmd_list_buffers_exec`<br>`sort_qsort` | `reproduce` | same as tmux | no |
| [`buffers.sample-clips-mid-escape`](#bufferssample-clips-mid-escape) | buffer_sample truncates escaped text at byte 200 and can split a multi-byte escape sequence | `paste_make_sample` | `reproduce` | same as tmux | no |
| [`buffers.append-without-b-new-auto`](#buffersappend-without-b-new-auto) | set-buffer -a without -b creates a new automatic buffer instead of appending to the top buffer | `cmd_set_buffer_exec` | `reproduce` | same as tmux | no |
| [`buffers.only-named-three-outcomes`](#buffersonly-named-three-outcomes) | With only named buffers present, default paste-buffer succeeds silently while show-buffer reports no buffers and delete-buffer reports no buffer | `paste_get_top`<br>`cmd_paste_buffer_exec`<br>`cmd_save_buffer_exec`<br>`cmd_set_buffer_exec` | `reproduce` | same as tmux | no |

## keys

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`keys.unbind-q-exit-zero`](#keysunbind-q-exit-zero) | unbind-key -q on an error exits 0 with no output yet still aborts later commands in the same ; group | `cmd_unbind_key_exec`<br>`cmdq_next`<br>`cmdq_error` | `reproduce` | same as tmux | no |
| [`keys.unbind-all-root-recreates`](#keysunbind-all-root-recreates) | unbind-key -aT root immediately recreates an empty root table instead of removing it | `key_bindings_remove_table`<br>`server_client_set_key_table`<br>`server_client_create` | `reproduce` | same as tmux | no |
| [`keys.list-notes-missing-table-exit`](#keyslist-notes-missing-table-exit) | list-keys -N without -T ends the server after unbind-key -aT prefix | `cmd_list_keys_get_root_and_prefix`<br>`sort_get_key_bindings_table` | `undefined` | fixed: prints nothing | no |
| [`keys.note-zero-falls-back`](#keysnote-zero-falls-back) | A binding whose note is "0" prints its command instead of its note under list-keys -N | `cmd_list_keys_exec`<br>`format_true` | `reproduce` | same as tmux | no |
| [`keys.hex-ascii-distinct-from-char`](#keyshex-ascii-distinct-from-char) | A binding on 0x41 prints as A in list-keys yet fails lookup by A with unknown key | `key_string_lookup_string`<br>`key_string_lookup_key`<br>`cmd_list_keys_exec` | `outside` | same as tmux | no |
| [`keys.ctrl-nul-strchr`](#keysctrl-nul-strchr) | send-keys C-\[NUL] writes a NUL byte to the pane because C strchr matches the string terminator | `input_key_vt10x` | `reproduce` | fixed: prints nothing | no |
| [`keys.meta-ctrl-reject-partial`](#keysmeta-ctrl-reject-partial) | send-keys M-C-# writes a stray ESC byte before falling back to literal M-C-# | `input_key_vt10x`<br>`cmd_send_keys_inject_string` | `reproduce` | fixed: prints nothing | no |

## server

| Id | What tmux does | Upstream function | Model | Library | Reported upstream |
| --- | --- | --- | --- | --- | --- |
| [`server.move-window-r-double-link-hang`](#servermove-window-r-double-link-hang) | move-window -r hangs the server forever when a double-linked window has both links in lastw | `session_renumber_windows`<br>`format_cb_session_stack` | `undefined` | fixed: `1,2,0` | no |
| [`server.move-window-r-curw-in-lastw`](#servermove-window-r-curw-in-lastw) | move-window -r inserts curw into its own lastw when the current window is also linked in lastw | `session_renumber_windows`<br>`session_last`<br>`format_cb_session_stack` | `reproduce` | fixed: prints nothing | no |
| [`server.kill-window-a-double-link-destroys`](#serverkill-window-a-double-link-destroys) | kill-window -a kills the targeted window too and destroys the session when it is linked twice | `cmd_kill_window_all`<br>`server_kill_window` | `reproduce` | fixed: `s0:0:@0` | no |
| [`server.swap-pane-cross-window-resurrects-mark`](#serverswap-pane-cross-window-resurrects-mark) | Cross-window swap-pane hides the marked pane without clearing it, and swapping back resurrects the mark | `cmd_swap_pane_exec`<br>`server_check_marked`<br>`cmd_find_valid_state` | `reproduce` | fixed: `1` | no |
| [`server.break-pane-occupied-index-unzooms`](#serverbreak-pane-occupied-index-unzooms) | A rejected break-pane unzooms its mixed source window | `cmd_break_pane_exec`<br>`server_unzoom_window` | `reproduce` | not covered | no |
| [`server.kill-pane-filter-unzooms-with-no-matches`](#serverkill-pane-filter-unzooms-with-no-matches) | Bulk kill unzooms even when its filter rejects every pane | `cmd_kill_pane_all`<br>`server_unzoom_window` | `reproduce` | not covered | no |
| [`server.rotate-window-keeps-unfitted-overlay-size`](#serverrotate-window-keeps-unfitted-overlay-size) | Rotation copies the full-window display size of an unfitted zoom overlay | `spawn_pane`<br>`layout_assign_pane`<br>`window_push_zoom`<br>`cmd_rotate_window_exec` | `reproduce` | same as tmux | no |
| [`server.tiled-new-pane-on-zoomed-float-exit`](#servertiled-new-pane-on-zoomed-float-exit) | new-pane -L aimed at a zoomed floating pane ends the server | `cmd_split_window_exec`<br>`layout_get_tiled_cell`<br>`window_pane_is_floating`<br>`layout_split_check_space` | `undefined` | fixed: error `can't split a floating pane` | no |
| [`server.select-pane-direction-saves-overlay-geometry`](#serverselect-pane-direction-saves-overlay-geometry) | A directional selection saves changes to a zoom overlay even when focus stays put | `cmd_select_pane_exec`<br>`window_push_zoom`<br>`window_unzoom`<br>`window_pop_zoom` | `reproduce` | not covered | no |
| [`server.swap-pane-direction-error-unzooms`](#serverswap-pane-direction-error-unzooms) | A rejected directional swap unzooms a zoomed floating pane | `cmd_swap_pane_exec`<br>`window_push_zoom`<br>`window_unzoom` | `reproduce` | fixed: `1` | no |
| [`server.swap-pane-d-same-window-asymmetry`](#serverswap-pane-d-same-window-asymmetry) | swap-pane -d within one window keeps the active pane when it is -s but changes active when it is -t | `cmd_swap_pane_exec`<br>`window_set_active_pane` | `reproduce` | same as tmux | no |
| [`server.swap-window-d-selects-noncurrent`](#serverswap-window-d-selects-noncurrent) | swap-window -d switches the active window when swapping two non-current windows | `cmd_swap_window_exec`<br>`session_select` | `reproduce` | same as tmux | no |
| [`server.swap-window-breaks-target-mark`](#serverswap-window-breaks-target-mark) | swap-window breaks the mark when the target window holds the marked pane | `cmd_swap_window_exec`<br>`server_check_marked` | `reproduce` | fixed: `$0:0:@1` | no |
| [`server.list-windows-panes-line-is-total`](#serverlist-windows-panes-line-is-total) | list-windows and list-panes bind #{line} to the total row count n on every row instead of the 0-based index i | `cmd_list_windows_exec`<br>`cmd_list_panes_window` | `reproduce` | same as tmux | no |
| [`server.new-window-S-b-clobbers-wl`](#servernew-window-s-b-clobbers-wl) | new-window -S -b -n misses an existing name and silently ignores -b because the scan clobbers wl to NULL | `cmd_new_window_exec`<br>`winlink_shuffle_up` | `reproduce` | same as tmux | no |
| [`server.last-pane-empty-stack-two-panes`](#serverlast-pane-empty-stack-two-panes) | last-pane with an empty last_panes stack switches panes in a two-pane window but fails with three or more panes | `cmd_select_pane_exec` | `reproduce` | same as tmux | no |
| [`server.break-pane-d-single-pane-wraps-max`](#serverbreak-pane-d-single-pane-wraps-max) | break-pane -d on a single-pane current window at the minimum index wraps active_window_index to the maximum index | `cmd_break_pane_exec`<br>`server_link_window`<br>`session_detach`<br>`session_previous` | `reproduce` | same as tmux | no |
| [`server.canfail-options-vs-display-window`](#servercanfail-options-vs-display-window) | For a CANFAIL target with valid session and missing window, display-message sees the current window while show-options rejects it | `cmd_find_get_window_with_session`<br>`cmd_display_message_exec`<br>`options_scope_from_name` | `reproduce` | same as tmux | no |
| [`server.canfail-ambiguous-window-writes-first`](#servercanfail-ambiguous-window-writes-first) | set-window-option on an ambiguous window name silently succeeds and writes to the lowest-index matching window | `cmd_find_get_window_with_session`<br>`options_scope_from_name`<br>`cmd_set_option_exec` | `reproduce` | same as tmux | no |
| [`server.display-message-canfail-nulls-client`](#serverdisplay-message-canfail-nulls-client) | From an attached client, display-message -p on a missing target clears the client instead of falling back to the client's session | `cmd_display_message_exec`<br>`format_defaults` | `reproduce` | same as tmux | no |
| [`server.set-buffer-append-strips-automatic`](#serverset-buffer-append-strips-automatic) | set-buffer -a -b buffer0 strips the automatic flag so bare delete-buffer and #{buffer_name} no longer see it | `cmd_set_buffer_exec`<br>`paste_set` | `reproduce` | same as tmux | no |
| [`server.group-current-replacement-failed-spawn`](#servergroup-current-replacement-failed-spawn) | A failed spawn while replacing a group's current slot can end the server | `spawn_window`<br>`spawn_pane`<br>`session_group_synchronize_from` | `undefined` | fixed: error `create window failed: fork failed: Resource temporarily unavailable` | no |
| [`server.group-rekey-history-alias-hang`](#servergroup-rekey-history-alias-hang) | An automatic rekey after removal can make a grouped session's history query hang | `server_kill_window`<br>`session_renumber_windows`<br>`format_cb_session_stack` | `undefined` | fixed: `2,1,0`<br>`0` | no |
| [`server.group-new-session-t-collision-desync`](#servergroup-new-session-t-collision-desync) | new-session -t onto an ungrouped session whose name matches an existing group appends it without syncing its windows | `cmd_new_session_exec`<br>`session_group_add`<br>`session_group_synchronize_to` | `reproduce` | fixed: `a:0:@0`<br>`b:0:@0`<br>`g:0:@0` | no |
| [`server.group-move-window-r-desync`](#servergroup-move-window-r-desync) | move-window -r renumbers only the target member of a session group and leaves peers out of step | `cmd_move_window_exec`<br>`session_renumber_windows` | `reproduce` | fixed: `a:0:@0`<br>`a:1:@2`<br>`a:2:@3`<br>`b:0:@0`<br>`b:1:@2`<br>`b:2:@3` | no |
| [`server.group-move-window-b-same-group-desync`](#servergroup-move-window-b-same-group-desync) | move-window -b shifts target indexes before rejecting same-group relocation | `cmd_move_window_exec`<br>`session_move_winlink` | `reproduce` | fixed: `a:0:@0`<br>`a:2:@2`<br>`a:5:@3`<br>`b:0:@0`<br>`b:2:@2`<br>`b:5:@3` | no |
| [`server.group-kill-window-diff-base-index-desync`](#servergroup-kill-window-diff-base-index-desync) | kill-window with renumber-windows on renumbers each group peer with its own base-index | `server_kill_window`<br>`session_renumber_windows` | `reproduce` | fixed: `a:0:@0`<br>`a:1:@3`<br>`b:0:@0`<br>`b:1:@3` | no |
| [`server.group-move-window-implicit-renumber-desync`](#servergroup-move-window-implicit-renumber-desync) | move-window without -s with renumber-windows on renumbers only the source member of a group | `cmd_move_window_exec`<br>`session_renumber_windows` | `reproduce` | fixed: `a:0:@3`<br>`a:1:@4`<br>`b:0:@3`<br>`b:1:@4`<br>`x:0:@0`<br>`x:3:@1` | no |
| [`server.set-hook-R-cycle-hangs`](#serverset-hook-r-cycle-hangs) | A cyclic set-hook -R hook runs without a recursion limit and hangs the server | `cmd_set_hook_exec`<br>`hooks_insert` | `reproduce` | fixed: error `recursive hook: @self` | no |
| [`server.select-window-detached-rearms-activity`](#serverselect-window-detached-rearms-activity) | Selecting a window in a detached session with monitor-activity on re-arms window_activity_flag after settling | `session_set_current`<br>`window_update_activity`<br>`alerts_check_activity` | `reproduce` | same as tmux | no |
| [`server.rotate-window-float-zorder`](#serverrotate-window-float-zorder) | rotate-window on a window with two floats leaves a tile before a float in list-panes -O z | `cmd_rotate_window_exec`<br>`window_pane_get_z` | `reproduce` | same as tmux | no |
| [`server.wait-for-signal-client-order`](#serverwait-for-signal-client-order) | wait-for -S resumes waiting clients in client-list order rather than wait arrival order | `cmd_wait_for_signal`<br>`cmdq_continue`<br>`server_loop` | `reproduce` | same as tmux | no |
| [`server.new-window-k-resurrects-mark`](#servernew-window-k-resurrects-mark) | new-window -k leaves marked_pane dangling and allocator reuse can resurrect pane_marked_set on the replacement pane | `spawn_window`<br>`window_destroy_panes`<br>`server_check_marked`<br>`cmd_find_valid_state` | `undefined` | fixed: `0\|0\|%2` | no |
| [`server.startup-source-file-depth-kept`](#serverstartup-source-file-depth-kept) | Each source-file run while the configuration loads raises the nesting depth for good, so the 51st is refused | `cmd_source_file_exec`<br>`cmd_source_file_complete`<br>`cmd_source_file_complete_cb` | `reproduce` | fixed: `50` | no |
| [`server.cli-show-buffer-consumes-stdout`](#servercli-show-buffer-consumes-stdout) | A CLI show-buffer consumes stdout for the command list | `cmd_save_buffer_exec`<br>`cmd_save_buffer_done`<br>`file_write_open` | `reproduce` | fixed: `yes`<br>`AFTER\n` | no |
| [`server.cli-save-buffer-consumes-stdout`](#servercli-save-buffer-consumes-stdout) | A CLI save-buffer to - writes raw bytes and consumes stdout | `cmd_save_buffer_exec`<br>`file_write_open` | `reproduce` | fixed: `yes`<br>`AFTER\n` | no |
| [`server.cli-print-before-show-buffer`](#servercli-print-before-show-buffer) | A CLI print prevents a following show-buffer from opening stdout | `cmd_save_buffer_exec`<br>`cmd_save_buffer_done`<br>`file_write_open` | `reproduce` | fixed: `BEFORE\n`<br>`yes`<br>`AFTER\n` | no |
| [`server.list-panes-format-overwrites-sort-array`](#serverlist-panes-format-overwrites-sort-array) | A pane loop can make list-panes revisit a pane | `cmd_list_panes_window`<br>`format_loop_panes`<br>`sort_get_panes_window` | `reproduce` | fixed: `%0;%1;` | no |
| [`server.list-windows-format-overwrites-sort-array`](#serverlist-windows-format-overwrites-sort-array) | A window loop overwrites the per-session list-windows array | `cmd_list_windows_exec`<br>`format_loop_windows`<br>`sort_get_winlinks_session` | `reproduce` | fixed: `session 0;1;`<br>`all 0;1;` | no |
| [`server.list-sessions-format-overwrites-sort-array`](#serverlist-sessions-format-overwrites-sort-array) | A session loop can make list-sessions revisit a session | `cmd_list_sessions_exec`<br>`format_loop_sessions`<br>`sort_get_sessions` | `reproduce` | fixed: `a;b;` | no |
| [`server.floating-only-resize-repeats-on-cli-exit`](#serverfloating-only-resize-repeats-on-cli-exit) | A floating-only window can emit two resize events without changing size | `layout_resize_check`<br>`resize_window`<br>`options_push_changes`<br>`server_client_lost` | `reproduce` | same as tmux | no |
| [`server.relink-after-foreign-link-resurrects-mark`](#serverrelink-after-foreign-link-resurrects-mark) | A mark that link-window moved onto another session's link can validate again once that link is freed and a new link of the window is made in the mark's session | `server_link_window`<br>`winlink_remove`<br>`server_check_marked`<br>`cmd_find_valid_state` | `undefined` | fixed: `1` | no |

## Fixed upstream

tmux 3.8a no longer does these. Each replay shows what the last version with the bug printed. The
library follows tmux 3.8a unless the row says otherwise.

| Id | What tmux did | Upstream function | Last seen in | Fixed in | What tmux does now | Library |
| --- | --- | --- | --- | --- | --- | --- |
| [`layout.border-status-mixed-spread`](#layoutborder-status-mixed-spread) | Spread can place a pane outside the window when it skips a nested split | `layout_spread_out`<br>`layout_spread_cell` | 3.8 | 3.8a (`566c2de6816a`) | The spread counts the nested split as a child and resizes it to its share, so the four panes tile the window under the status rows. | same as tmux |
| [`layout.spread-mixed-parent`](#layoutspread-mixed-parent) | Spreading a parent that mixes a pane with a nested split pushes a pane out of the window | `layout_spread_cell`<br>`layout_spread_out` | 3.8 | 3.8a (`566c2de6816a`) | The spread counts the nested split as a child and resizes it to its share, so the panes tile the window. A nested split that cannot shrink that far is recorded as layout.spread-squeezes-nested-split. | same as tmux |
| [`server.rotate-window-keeps-unfitted-float-size`](#serverrotate-window-keeps-unfitted-float-size) | Rotation copies the full-window display size of an unfitted float | `spawn_pane`<br>`layout_assign_pane`<br>`cmd_rotate_window_exec` | 3.8 | 3.8a (`839f682ce0b3`) | The window is zoomed after a floating -Z creation, and the unzoom before the rotation fits the float to its cell. With -A in a window that is not zoomed the float still skips the fit: server.rotate-window-keeps-unfitted-overlay-size. | same as tmux |

## Reading a replay

Each entry under [replays](#replays) is a small table. These are its rows. Each call ran with
`LC_ALL=C.UTF-8`.

| Row | Means |
| --- | --- |
| Start | The `tmux` call that starts the server. Every call in a replay uses `-f /dev/null` unless the entry has a config. |
| Config, File | The config the server starts with and the files it reads. `{dir}` stands for the folder that holds them. |
| Setup, Commands | One `tmux` call each, in order. |
| Environment | Variables set for the observing call. |
| Clients, Steps | Control mode clients (`tmux -C attach-session`) attached to the named sessions, then what happens, in order. |
| Client | One control mode client attached to that session sends the observe line. |
| Observe | The last call. What it prints is the quirk. |
| Command string | Bytes tmux parses as commands. They go in with `set-option -s default-client-command` and come back with `show-options -sv default-client-command`. |
| Argument list | Arguments tmux parses as commands. They go in with `bind-key` and come back with `list-keys -F '#{key_command}'`. |
| Config file | Bytes given to `source-file -n -v -` on standard input. |
| tmux prints | Standard output, one line of output per line of the cell. |
| Reason | Why tmux does it, read from its source. |
| Last seen in | The last tmux version that had the bug. `tmux prints` is from that version. |
| Fixed in | The tmux version and commit that fixed it. |
| tmux now | What tmux does since the fix. |
| Library prints | The library's answer to the same replay. |
| Recorded run | The commands of the library's record, where they are not the replay's. `tmux there` and `Library there` are the two answers to that run. |
| `\n`, `\xNN` | One byte that has no printable form. |

How the server starts depends on the area:

| Area | Start |
| --- | --- |
| layout, server entries with a `Start` row | `Start` creates the server and its one session. |
| parse | The server starts with `exit-empty` off and no session. |
| find, format | The server starts with `exit-empty` off, `default-command` set to `cat` and `automatic-rename` off for every window. |
| options, env, buffers, keys | A setup that begins with `new-session` starts the server. Any other starts it with `exit-empty` off. |
| other server entries | The server starts with `exit-empty` off and `automatic-rename` off for every window. |

## Replays

### `layout.full-split-zero-rows`

| Quirk | A full-width split can leave a pane with zero rows |
| --- | --- |
| Start | `new-session -d -x 20 -y 5` |
| Commands | `split-window -d -v -f -l 1 -t %0`<br>`split-window -d -h -t %0`<br>`split-window -d -v -t %0`<br>`split-window -d -h -f -t %0` |
| Observe | `list-panes -F '#{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `%0 0,0 5x1`<br>`%3 0,2 5x0`<br>`%2 6,0 4x2`<br>`%1 0,3 10x2`<br>`%4 11,0 9x5` |
| Reason | layout_new_pane_size caps a cell at what is left minus that cell's own minimum, not what the cells after it need. A first child already at its minimum height is shrunk below it by a split in the other direction, and layout_set_size_check only looks along the direction of the split. |
| Library | fixed. A full-width split whose result would leave a zero-height pane fails and keeps the layout unchanged. |
| Library prints | `error "no space for a new pane"; layout unchanged (%0 0,0 10x1; %3 0,2 10x1; %2 11,0 9x3; %1 0,4 20x1)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.zoomed-full-split-zero-rows`

| Quirk | A zoomed full split retains zero rows in the saved layout |
| --- | --- |
| Start | `new-session -d -x 20 -y 5` |
| Commands | `split-window -dfv -l 1 -t %0`<br>`split-window -dh -t %0`<br>`split-window -dv -t %0`<br>`split-window -dfhZ -t %0` |
| Observe | `list-panes -F '#{window_zoomed_flag} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `1 %0 0,0 20x5`<br>`1 %3 0,2 5x0`<br>`1 %2 6,0 4x2`<br>`1 %1 0,3 10x2`<br>`1 %4 0,0 20x5` |
| Reason | window_zoom saves the layout root and replaces the visible root without checking the dimensions of the saved panes. |
| Library | fixed. A full-width split that keeps the zoom fails the same way when the layout saved for the zoom would hold a zero-height pane. |
| Library prints | `error "no space for a new pane"; layout unchanged and not zoomed (%0 0,0 10x1; %3 0,2 10x1; %2 11,0 9x3; %1 0,4 20x1)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.border-status-minimum-even-vertical`

| Quirk | Even-vertical can skip spreading when the status row leaves insufficient space |
| --- | --- |
| Start | `new-session -d -x 20 -y 3` |
| Commands | `split-window -dh -t %0`<br>`set-window-option pane-border-status top`<br>`select-layout even-vertical` |
| Observe | `list-panes -F '#{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `%0 0,1 20x2`<br>`%1 0,4 20x3` |
| Reason | layout_set_even initializes both children to the old window height. The spread quotient is zero after the status row is reserved, so those heights are retained. |
| Library | fixed. The even-vertical preset grows the window by the status row when the panes and the row do not fit, so both panes stay inside it. |
| Library prints | `20x4 %0 0,1 20x1; 20x4 %1 0,3 20x1` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.full-split-server-exit`

| Quirk | A full-width split can end the server |
| --- | --- |
| Start | `new-session -d -x 20 -y 7` |
| Commands | `split-window -d -v -f -l 1 -t %0`<br>`split-window -d -h -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`split-window -d -v -t %0`<br>`split-window -d -h -f -t %0` |
| Observe | `list-panes -F '#{pane_id}'` |
| tmux | the server exits |
| Reason | In layout_resize_child_cells the space left reaches zero and is decremented again. The unsigned value wraps and the last pane is given about four billion rows. |
| Library | fixed. A full-width split whose child refit would underflow fails cleanly instead of wrapping an unsigned size. |
| Library prints | `error "no space for a new pane"; layout unchanged (%0 0,0 10x1; %4 0,2 10x1; %3 0,4 10x1; %2 11,0 9x5; %1 0,6 20x1)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.split-before-oversize`

| Quirk | split-window -b -l larger than the pane gives one cell |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -d -h -b -l 200 -t %0` |
| Observe | `list-panes -F '#{pane_id} #{pane_width}'` |
| tmux prints | `%1 1`<br>`%0 78` |
| Reason | The size left for the old pane is computed by an unsigned subtraction that wraps when the request is larger than the pane, and the clamp after it turns the wrapped value into the largest size for the old pane. Without -b the same request gives the new pane 78 columns. |
| Library | same as tmux. Before-split commands using oversized size requests can rely on the new pane receiving one cell. |

### `layout.requested-size-reapplied`

| Quirk | A requested window size is applied again after later commands |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -d -h -t %0`<br>`split-window -d -h -t %0`<br>`resize-window -x 4 -y 24`<br>`kill-pane -t %2` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_width}'` |
| tmux prints | `4x24 %0 1`<br>`4x24 %1 2` |
| Reason | Three panes side by side need five columns, so the window stops at 5x24. tmux keeps the request for four and shrinks the window once kill-pane makes room. |
| Library | same as tmux. Scripts can request a size before removing panes and rely on the stored request being applied when space permits. |

### `layout.tiled-narrow-rows`

| Quirk | The tiled preset in a one-column window leaves rows narrower than the window |
| --- | --- |
| Start | `new-session -d -x 1 -y 5` |
| Commands | `split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`select-layout tiled` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `3x5 %0 0,0 1x2`<br>`3x5 %2 2,0 1x2`<br>`3x5 %1 0,3 1x2` |
| Reason | Three panes need two columns. The window grows to three columns to hold the first row, but the second row keeps the old width of one, so two cells of it belong to no pane. |
| Library | fixed. Applying the tiled preset in a window narrower than the columns and their borders would fail to tile and is rejected. |
| Library prints | `error "not enough space for layout"; layout unchanged (1x5 %0 0,0 1x1; %2 0,2 1x1; %1 0,4 1x1)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.tiled-narrow-server-exit`

| Quirk | The tiled preset with seven panes in a one-column window ends the server |
| --- | --- |
| Start | `new-session -d -x 1 -y 13` |
| Commands | `split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`split-window -d -v -l 1 -t %0`<br>`select-layout tiled` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux | the server exits |
| Reason | Seven panes make three columns. The column width is computed by an unsigned subtraction that wraps when the window is narrower than the borders between the columns. |
| Library | fixed. Applying the tiled preset when subtracting borders would underflow fails cleanly and preserves the layout. |
| Library prints | `error "not enough space for layout"; layout unchanged (1x13 with seven 1x1 panes)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.spread-squeezes-nested-split`

| Quirk | Spread can shrink a nested split below what its panes can give, leaving a pane outside the window |
| --- | --- |
| Start | `new-session -d -x 12 -y 5` |
| Commands | `split-window -d -h -l 7 -t %0`<br>`split-window -d -v -t %1`<br>`split-window -d -h -l 1 -t %1`<br>`split-window -d -h -l 1 -t %1`<br>`split-window -d -h -l 1 -t %1`<br>`select-layout -E -t %0` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `12x5 %0 0,0 6x5`<br>`12x5 %1 7,0 1x2`<br>`12x5 %5 9,0 1x2`<br>`12x5 %4 11,0 1x2`<br>`12x5 %3 13,0 1x2`<br>`12x5 %2 7,3 5x2` |
| Reason | Since 3.8a the spread gives a nested split its share and resizes it. layout_resize_adjust records the new size on the split first and then takes one column at a time from its children, stopping when none can give more. The four one-column panes cannot shrink, so the split is recorded as five columns wide while its panes still span seven, and the last pane ends two columns past the window. 3.8 skipped the nested split and left this window as it was. |
| Library | fixed. A nested split that cannot shrink to its even share keeps the smallest size its panes allow and the other children share the rest, so no pane ends outside the window. Here the split is already at that size and the panes stay where they are. |
| Library prints | `12x5 %0 0,0 4x5; 12x5 %1 5,0 1x2; 12x5 %5 7,0 1x2; 12x5 %4 9,0 1x2; 12x5 %3 11,0 1x2; 12x5 %2 5,3 7x2` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.main-pane-height-zero`

| Quirk | main-pane-height 0 gives the main pane zero rows |
| --- | --- |
| Start | `new-session -d -x 3 -y 5` |
| Commands | `set-window-option main-pane-height 0`<br>`split-window -d -v -t %0`<br>`select-layout main-horizontal` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `3x5 %0 0,0 3x0`<br>`3x5 %1 0,1 3x4` |
| Reason | The option accepts 0 and the preset uses it as the main pane's height without a lower bound. |
| Library | fixed. A configured main pane size of zero is clamped to one cell so every pane keeps a positive size. |
| Library prints | `3x5 %0 0,0 3x1; 3x5 %1 0,2 3x3` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.string-single-child`

| Quirk | A layout string can install a split with a single child |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout 2a46,10x4,0,0{10x4,0,0,0}` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"h","w":10,"h":4,"x":0,"y":0,"c":[{"t":"p","w":10,"h":4,"x":0,"y":0,"a":true,"i":0,"I":"%0"}]}}` |
| Reason | The parser accepts a left-right split holding one pane. The pane still fills the window, but the tree is one no tmux command builds, and the model's invariant asks for two children. |
| Library | same as tmux. A saved classic layout string can use a one-child split and restore the same pane rectangle. |

### `layout.string-empty-branch-server-exit`

| Quirk | A layout string with more cells than panes can end the server |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout 7cb2,11x4,0,0{3x4,0,0,0,3x4,4,0,1,3x4,8,0[3x4,8,0,2]}` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux | the server exits |
| Reason | The string has three cells and the window one pane, so two cells are removed from the bottom right. Removing the first leaves the nested split empty, and removing the second starts from that empty split. |
| Library | fixed. A classic layout string whose bottom-right trimming reaches an empty branch is rejected instead of crashing. |
| Library prints | `error "invalid layout"; layout unchanged (80x24 %0 0,0 80x24)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.json-active-on-last-stack`

| Quirk | A JSON layout without a puts the active pane on its own last-pane stack |
| --- | --- |
| Start | `new-session -d -x 81 -y 25` |
| Commands | `split-window -h -d`<br>`select-layout '{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"l":0,"i":0},{"t":"p","w":40,"h":25,"x":41,"y":0,"l":2,"i":1}]}}'`<br>`last-pane` |
| Observe | `display-message -p '#{pane_id} #{window_layout}'` |
| tmux prints | `%0 {"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"a":true,"i":0,"I":"%0"},{"t":"p","w":40,"h":25,"x":41,"y":0,"l":1,"i":1,"I":"%1"}]}}` |
| Reason | layout_parse_apply_ctx skips pushing a pane onto w->last_panes only when its parsed record has active == 1, not when it happens to be w->active. When no cell sets a to true and the already active pane %0 carries l:0, %0 is pushed to the head of w->last_panes; last-pane then picks %0 as a no-op, and layout_append_v2 prints a:true for %0 while counting its stack slot so %1 prints l:1 with no l:0. |
| Library | fixed. The active pane is never placed on its own last-pane stack when rebuilding focus from a JSON layout. |
| Library prints | `%1 {"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":40,"h":25,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}}` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.json-false-active-hides-last`

| Quirk | Setting a to false suppresses both validation and recording of l on that pane |
| --- | --- |
| Start | `new-session -d -x 81 -y 25` |
| Commands | `split-window -h`<br>`select-layout '{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"a":false,"l":"ignored","i":0},{"t":"p","w":40,"h":25,"x":41,"y":0,"i":1}]}}'` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":40,"h":25,"x":0,"y":0,"i":0,"I":"%0"},{"t":"p","w":40,"h":25,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}}` |
| Reason | layout_parse_json_layout checks json_find(node, "l") in an else-if branch after json_find(node, "a") != NULL. Presence of a with value false therefore prevents reading or type-checking l, accepting invalid l values and dropping even a valid l from the rebuilt last-pane stack. |
| Library | same as tmux. Stored JSON layouts can rely on the presence of a suppressing validation and use of l. |

### `layout.json-escaped-keys-raw`

| Quirk | JSON escapes are validated but never decoded, so escaped keys neither match nor collide |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout '{"V":2,"L":{"\u0074":"wrong","t":"p","w":40,"h":12,"x":0,"y":0,"i":0}}'`<br>`select-layout '{"V":2,"L":{"\u0074":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'` |
| Observe | `display-message -p '#{window_width}x#{window_height} #{window_layout}'` |
| tmux prints | `40x12 {"V":2,"L":{"t":"p","w":40,"h":12,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}` |
| Reason | json_parse_key copies the raw slice between quotes without decoding escapes and compares keys with raw strcmp. An object with both \\u0074 and t therefore passes duplicate-key detection and resizes the window to 40x12, while an object with only \\u0074 fails key "t" not found. |
| Library | same as tmux. Layout producers can depend on raw JSON key matching and the corresponding duplicate-key rules. |

### `layout.json-root-repair-off-by-one`

| Quirk | Root size repair skips a split whose width and height are both one cell too large |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -h -d`<br>`select-layout '{"V":2,"L":{"t":"h","w":81,"h":24,"x":0,"y":0,"c":[{"t":"p","w":30,"h":24,"x":0,"y":0,"i":0},{"t":"p","w":49,"h":24,"x":31,"y":0,"i":1}]}}'`<br>`select-layout '{"V":2,"L":{"t":"h","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":10,"h":24,"x":0,"y":0,"i":0},{"t":"p","w":69,"h":24,"x":11,"y":0,"i":1}]}}'` |
| Observe | `list-panes -F '#{pane_id} #{pane_width}x#{pane_height}'` |
| tmux prints | `%0 30x24`<br>`%1 49x24` |
| Reason | layout_parse checks lc->g.sx != sx \|\| lc->g.sy != sy against the unsubtracted accumulators (sum + 1 and child height + 1) before writing sx - 1 and sy - 1. A root with w:81, h:24 is repaired to 80x24 and accepted, whereas w:81, h:25 matches both unsubtracted accumulators, skips repair, and is rejected by layout_check with size mismatch after applying layout. |
| Library | same as tmux. The repair threshold is observable accepted syntax, and layout-custom.c checks the candidate before resizing or replacing the live layout. |

### `layout.json-trim-exceeds-maximum`

| Quirk | Trimming excess JSON cells can grow a window past 10000 columns so its own dump is rejected |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout '{"V":2,"L":{"t":"h","w":10000,"h":10,"x":0,"y":0,"c":[{"t":"p","w":10000,"h":10,"x":0,"y":0,"i":0},{"t":"p","w":10000,"h":10,"x":0,"y":0,"i":1}]}}'`<br>`select-layout '{"V":2,"L":{"t":"p","w":20001,"h":10,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}'` |
| Observe | `display-message -p '#{window_width}x#{window_height} #{window_layout}'` |
| tmux prints | `20001x10 {"V":2,"L":{"t":"p","w":20001,"h":10,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}` |
| Reason | When trimming an excess 10000-column cell from a two-cell layout for a one-pane window, layout_destroy_cell adds its width plus border to the surviving cell without enforcing PANE_MAXIMUM, and window_resize installs a 20001-column window. Passing the resulting #{window_layout} JSON back to select-layout then fails with invalid width 20001. |
| Library | fixed. Trimming excess cells from a JSON layout must reject any resulting window dimension above 10000. |
| Library prints | `error "invalid width 20001"; layout unchanged (80x24 %0 0,0 80x24)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.json-v1-unary-unroundtrippable`

| Quirk | A unary split installed by a classic string dumps as JSON that select-layout rejects |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout 2a46,10x4,0,0{10x4,0,0,0}`<br>`select-layout '{"V":2,"L":{"t":"h","w":20,"h":8,"x":0,"y":0,"c":[{"t":"p","w":20,"h":8,"x":0,"y":0,"i":0}]}}'` |
| Observe | `display-message -p '#{window_width}x#{window_height} #{window_layout}'` |
| tmux prints | `10x4 {"V":2,"L":{"t":"h","w":10,"h":4,"x":0,"y":0,"c":[{"t":"p","w":10,"h":4,"x":0,"y":0,"a":true,"i":0,"I":"%0"}]}}` |
| Reason | layout_construct_v1 accepts a one-child split and layout_append_v2 prints it with a single-element c array, but layout_parse_json_layout requires every h or v node to have at least two children and rejects the dumped JSON with nodes must have more than one child. |
| Library | same as tmux. Classic unary splits and the JSON validator have different accepted syntax, and it is unclear which dump or input behavior existing scripts would expect to change. |

### `layout.json-index-is-rank-id-ignored`

| Quirk | Pane IDs in JSON are ignored and i assigns cells by relative rank without reordering panes |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -h -d`<br>`select-layout '{"V":2,"L":{"t":"h","w":80,"h":24,"x":99,"y":-5,"c":[{"t":"p","w":30,"h":24,"x":500,"y":-100,"a":true,"i":30,"I":123},{"t":"p","w":49,"h":24,"x":-12,"y":44,"l":9,"i":7,"I":{"ignored":true}}]}}'` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":30,"h":24,"x":0,"y":0,"a":true,"i":1,"I":"%1"},{"t":"p","w":49,"h":24,"x":31,"y":0,"l":0,"i":0,"I":"%0"}]}}` |
| Reason | layout_parse_json_layout never looks up key I (even wrong types pass after json.c validation), layout_fix_offsets overwrites arbitrary tiled x and y offsets in \[-10000, 10000], and layout_assign_from_ctx sorts surviving cells by i and zips them with w->panes without changing pane list order, so sparse reversed i puts %1 in the left cell while keeping %0 at index 0. |
| Library | same as tmux. Layout tools can rely on i determining the mapping by rank while I and tiled offsets do not control pane identity. |

### `layout.json-no-active-clears-last`

| Quirk | A JSON layout omitting a and l keeps the active pane but empties the last-pane stack |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -h`<br>`split-window -v`<br>`select-layout '{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"i":0},{"t":"v","w":39,"h":24,"x":41,"y":0,"c":[{"t":"p","w":39,"h":12,"x":41,"y":0,"i":1},{"t":"p","w":39,"h":11,"x":41,"y":13,"i":2}]}]}}'` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"i":0,"I":"%0"},{"t":"v","w":39,"h":24,"x":41,"y":0,"c":[{"t":"p","w":39,"h":12,"x":41,"y":0,"i":1,"I":"%1"},{"t":"p","w":39,"h":11,"x":41,"y":13,"a":true,"i":2,"I":"%2"}]}]}}` |
| Reason | Unlike a classic V1 layout string, which leaves w->last_panes untouched, layout_parse_apply_ctx unconditionally empties w->last_panes before rebuilding it solely from cells that supplied l, so omitting a and l retains the active pane but wipes the history stack. |
| Library | same as tmux. A layout restore can deliberately clear last-pane history by omitting a and l. |

### `layout.json-unzooms-on-error`

| Quirk | A rejected JSON select-layout still unzooms a zoomed window |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `split-window -h`<br>`resize-pane -Z`<br>`select-layout '{bad}'` |
| Observe | `display-message -p '#{window_zoomed_flag} #{window_layout}'` |
| tmux prints | `0 {"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":39,"h":24,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}}` |
| Reason | cmd_select_layout_exec calls server_unzoom_window(w) before calling layout_parse and never rezooms on error, so even a syntactically invalid JSON argument unzooms the window before failing. |
| Library | fixed. A rejected JSON select-layout leaves the window zoomed and its layout unchanged. |
| Library prints | `error "tokenization error: bad}"; window stays zoomed (1 {"V":2,"L":{"t":"h","w":80,"h":24,"x":0,"y":0,"c":[{"t":"p","w":40,"h":24,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":39,"h":24,"x":41,"y":0,"a":true,"i":1,"I":"%1"}]}})` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `layout.json-trim-checks-before-drop`

| Quirk | Duplicate marks in trimmed cells still fail, while a sole active mark in a trimmed cell is dropped |
| --- | --- |
| Start | `new-session -d -x 81 -y 25` |
| Commands | `split-window -h -d`<br>`select-layout '{"V":2,"L":{"t":"v","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":81,"h":7,"x":0,"y":0,"i":4},{"t":"p","w":81,"h":7,"x":0,"y":8,"l":3,"i":19},{"t":"p","w":81,"h":9,"x":0,"y":16,"a":true,"i":0}]}}'`<br>`select-layout '{"V":2,"L":{"t":"v","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":81,"h":10,"x":0,"y":0,"a":true,"i":0},{"t":"p","w":81,"h":6,"x":0,"y":11,"i":1},{"t":"p","w":81,"h":7,"x":0,"y":18,"a":true,"i":2}]}}'` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"v","w":81,"h":25,"x":0,"y":0,"c":[{"t":"p","w":81,"h":7,"x":0,"y":0,"a":true,"i":0,"I":"%0"},{"t":"p","w":81,"h":17,"x":0,"y":8,"l":0,"i":1,"I":"%1"}]}}` |
| Reason | layout_construct validates num_active \<= 1 and distinct i, z, and l across all parsed cells before layout_parse trims excess bottom-right cells. Thus the second command trims away the sole a:true cell and keeps %0 active, while the third fails more than one active pane even though the duplicate a:true sits in the cell trimming would discard. |
| Library | same as tmux. Layout producers can rely on validation covering all supplied cells and on trimmed cells losing their marks. |

### `layout.json-form-feed-leading-only`

| Quirk | A leading form feed dispatches to JSON while a form feed inside the JSON fails tokenization |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout '\x0c{"V":2,"L":{"t":"p","w":40,"h":12,"x":0,"y":0,"i":0}}'`<br>`select-layout '{\x0c"V":2,"L":{"t":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'` |
| Observe | `display-message -p '#{window_width}x#{window_height} #{window_layout}'` |
| tmux prints | `40x12 {"V":2,"L":{"t":"p","w":40,"h":12,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}` |
| Reason | layout_construct skips leading C isspace bytes (including \\v and \\f) before testing for '{', so a leading form feed enters json_parse and succeeds, whereas json_tokenize_input only skips space, tab, LF and CR and rejects a form feed inside the object with tokenization error. |
| Library | same as tmux. Leading layout whitespace and JSON token whitespace define accepted input that layout files can rely on. |

### `layout.json-empty-string-and-null-rejected`

| Quirk | Empty strings, null, floats and non-object arrays fail even on ignored unknown keys |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `select-layout '{"V":2,"extra":{"k":[{}]},"L":{"t":"p","w":40,"h":12,"x":0,"y":0,"i":0}}'`<br>`select-layout '{"V":2,"extra":"","L":{"t":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'`<br>`select-layout '{"V":2,"extra":null,"L":{"t":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'`<br>`select-layout '{"V":2,"extra":[1],"L":{"t":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'`<br>`select-layout '{"V":2,"extra":1.0,"L":{"t":"p","w":20,"h":6,"x":0,"y":0,"i":0}}'` |
| Observe | `display-message -p '#{window_width}x#{window_height} #{window_layout}'` |
| tmux prints | `40x12 {"V":2,"L":{"t":"p","w":40,"h":12,"x":0,"y":0,"a":true,"i":0,"I":"%0"}}` |
| Reason | json.c parses the entire document into a restricted subset before layout_parse_json looks up V and L: strings must be non-empty, arrays may contain only objects, numbers must be base-10 64-bit signed integers, and null is absent. Unknown keys that satisfy this subset succeed (resizing to 40x12), while standard JSON empty strings, null, integer arrays and floats are rejected. |
| Library | same as tmux. Layout tools can rely on the accepted JSON subset and its validation of fields the layout loader ignores. |

### `parse.assignment-after-semicolon`

| Quirk | A bare assignment after a semicolon discards earlier commands |
| --- | --- |
| Command string | `display-message a ; FOO=bar ; display-message c` |
| tmux prints | `display-message c` |
| Reason | In cmd-parse.y, a bare assignment reduces to a command with an empty argument list. The commands ';' command rule requires non-empty arguments and otherwise frees all earlier commands on the line, so display-message a ; FOO=bar yields nothing and only commands after another semicolon survive. |
| Library | same as tmux. Configurations can rely on the current command grouping and assignment behavior around semicolons. |

### `parse.escaped-nul-truncates`

| Quirk | An escaped NUL byte cuts off the rest of the word |
| --- | --- |
| Command string | `send-keys "a\000\377b"` |
| tmux prints | `send-keys a` |
| Reason | yylex_token_escape appends a zero byte for \\000 and keeps reading the rest of the quoted token, and yylex_token returns the buffer as a NUL-terminated C string. Every later stage measures the word with C string functions, so the embedded NUL ends the argument at a. |
| Library | fixed. a byte is a byte: an escaped NUL stays in the word instead of truncating it at the first zero byte |
| Library prints | `send-keys a\000\377b` |
| Record | [`differences-parse.json`](../conformance/differences-parse.json) |

### `parse.byte-ff-as-eof`

| Quirk | A 0xff byte in a string is read as end of input |
| --- | --- |
| Command string | `display-message a \xff\xff display-message b` |
| In hex | `646973706c61792d6d657373616765206120ffff20646973706c61792d6d6573736167652062` |
| tmux prints | `display-message a` |
| Reason | For buffered strings, yylex_getc1 reads ps->buf\[ps->off++] as a signed char and widens it to int, turning 0xff into -1 (EOF) on platforms with signed char. Inside a word such as display-message x\\xffy a single 0xff ends the token and splits it into two arguments, while two 0xff bytes outside a word trigger the synthetic newline and end parsing, dropping display-message b. |
| Library | fixed. a byte is a byte: 0xff is treated as an ordinary byte instead of EOF from signed-char widening |
| Library prints | error `command display-message: too many arguments (need at most 1)` |
| Record | [`differences-parse.json`](../conformance/differences-parse.json) |

### `parse.unicode-above-max`

| Quirk | \\U accepts code points beyond Unicode |
| --- | --- |
| Command string | `display-message "\U00110000"` |
| tmux prints | `display-message \xf4\x90\x80\x80`, in hex `646973706c61792d6d65737361676520f4908080` |
| Reason | yylex_token_escape parses eight hex digits for \\U and hands the value directly to wctomb without checking the U+10FFFF upper bound. Under glibc in a UTF-8 locale, wctomb encodes 0x110000 as the four bytes f4 90 80 80, and utf8_stravis prints those bytes unescaped. |
| Library | fixed. \\U rejects code points above U+10FFFF with tmux's invalid escape error instead of encoding non-Unicode UTF-8 |
| Library prints | error `invalid \U argument` |
| Record | [`differences-parse.json`](../conformance/differences-parse.json) |

### `parse.unterminated-quote`

| Quirk | A quote left open at the end of the input is accepted |
| --- | --- |
| Command string | `display-message "unterminated` |
| tmux prints | `display-message unterminated` |
| Reason | yylex_token breaks out of its scan loop on EOF even while state is SINGLE_QUOTES or DOUBLE_QUOTES and returns the buffer without raising an error. An unclosed quote at the end of a string or file therefore finishes the token normally. |
| Library | same as tmux. Existing command strings and configurations can rely on an open quote being closed by end of input. |

### `parse.repeated-optional-flag`

| Quirk | A repeated optional-value flag drops its argument when printed |
| --- | --- |
| Command string | `resize-pane -D -D7` |
| tmux prints | `resize-pane -D --` |
| Reason | args_parse_flag_argument records ARGS_ENTRY_OPTIONAL_VALUE through args_set only when creating the flag entry on its first occurrence. For resize-pane -D -D7 that flag stays set after 7 is stored, so args_print skips the value list and prints resize-pane -D --. In the reverse order, resize-pane -D7 -D prints resize-pane -D 7 and drops the second bare -D. |
| Library | same as tmux. Scripts that print or inspect bindings can rely on the option printer's handling of repeated optional flags. |

### `parse.print-drops-double-dash`

| Quirk | Printing a command drops -- before a dash-leading positional argument |
| --- | --- |
| Argument list | `display-message -- -p` |
| tmux prints | `display-message -p` |
| Reason | args_print emits -- only after a trailing flag marked ARGS_ENTRY_OPTIONAL_VALUE and never checks whether the first positional argument begins with a dash. Passing display-message -- -p therefore prints display-message -p, which reparses -p as a flag instead of a message. |
| Library | same as tmux. Scripts can consume the existing printed command form even though reparsing it can change a dash-leading argument. |

### `parse.elif-assignment-after-match`

| Quirk | Assignments in %elif and %else run even after an earlier %if matched |
| --- | --- |
| Command string | `%if 1 A=1 %elif 1 A=2 %endif ; display-message $A` |
| tmux prints | `display-message 2` |
| Reason | if_elif replaces ps->scope->flag with the new condition without checking whether an earlier branch in the chain already matched, and if_else simply negates that latest flag. Because assignment calls environ_put whenever all active scope flags are true, assignments in a later true %elif or an %else after a false %elif still overwrite earlier variables even though the branch's commands are discarded. |
| Library | same as tmux. Configurations can depend on the resulting environment values, and the assignments occur within one conditional evaluation. |

### `parse.single-quote-vis-escape`

| Quirk | Single-quoted output backslash-escapes characters that single quotes keep literal |
| --- | --- |
| Command string | `send-keys 'a"b\c'` |
| tmux prints | `send-keys 'a"b\\c'` |
| Reason | When an argument contains a double quote and none of the double-quote triggers, args_escape wraps it in single quotes but still runs utf8_stravis with VIS_CSTYLE, VIS_OCTAL, VIS_TAB, and VIS_NL. That doubles backslashes and escapes control characters inside single quotes even though yylex_token treats backslashes literally there, so reparsing the printed command alters the argument. |
| Library | same as tmux. Consumers of printed commands can depend on the current escaping even when it prevents a round trip. |

### `parse.alias-disables-block-aliases`

| Quirk | Expanding a command-alias disables configured aliases inside its block arguments |
| --- | --- |
| Command string | `choose-window { splitp }` |
| tmux fails with | `unknown command: splitp` |
| Reason | cmd_parse_expand_alias appends the caller's remaining arguments, including { ... } blocks, to the expanded alias and calls cmd_parse_build_commands with CMD_PARSE_NOALIAS set to prevent recursive alias expansion. Because CMD_PARSE_NOALIAS remains set while building those attached blocks, configured aliases such as splitp fail with unknown command while built-in aliases like ls still resolve. |
| Library | same as tmux. Configurations can rely on built-in aliases remaining available while configured aliases are suppressed inside an expanded alias argument. |

### `parse.nul-ends-percent-keyword`

| Quirk | A NUL byte in a sourced file ends a % keyword and leaves an empty condition |
| --- | --- |
| Config file | `list-sessions`<br>`%if\x001`<br>`list-windows`<br>`%endif` |
| In hex | `6c6973742d73657373696f6e730a25696600310a6c6973742d77696e646f77730a25656e6469660a` |
| tmux prints | `-:1: list-sessions` |
| Reason | yylex_get_word stops scanning a % word when strchr(" \\t\\n", ch) is non-null. Because C strchr matches byte 0 against the string terminator, a NUL right after %if closes the keyword as IF and is pushed back to start the next word, whose C-string prefix is empty, so %if\\x001 evaluates as false and silently drops list-windows instead of raising syntax error. |
| Library | fixed. a byte is a byte: a NUL byte does not terminate a % directive keyword in a sourced file |
| Recorded run | `source-file -n -v -` |
| tmux there | `-:1: list-sessions` |
| Library there | `-:2: syntax error` |
| Record | [`differences-parse.json`](../conformance/differences-parse.json) |

### `parse.nul-protects-quoted-hash`

| Quirk | A NUL byte after # in a multiline quoted string suppresses comment stripping and truncates the word |
| --- | --- |
| Config file | `display-message "a`<br>`  #\x00drop`<br>`  b"` |
| In hex | `646973706c61792d6d6573736167652022610a2020230064726f700a202062220a` |
| tmux prints | `-:3: display-message "a\n#"` |
| Reason | After a newline inside quotes, yylex_token strips a comment starting at # unless strchr(",#{}:", ch) is non-null for the byte after #. Because C strchr matches byte 0 against the string terminator, #\\x00 keeps the literal # and appends the NUL byte, cutting the argument at a\\n# instead of stripping the comment line and keeping b. |
| Library | fixed. a byte is a byte: a NUL byte after # in a multiline quoted string does not suppress comment stripping or truncate the word |
| Recorded run | `source-file -n -v -` |
| tmux there | `-:3: display-message "a\n#"` |
| Library there | `-:3: display-message a\n\nb` |
| Record | [`differences-parse.json`](../conformance/differences-parse.json) |

### `parse.plain-assign-clears-hidden`

| Quirk | A plain assignment to a hidden variable clears its hidden mark |
| --- | --- |
| Command string | `%hidden KEEP=1`<br>`%hidden DROP=1`<br>`DROP=2`<br>`display-message $DROP` |
| tmux prints | `display-message 2` |
| Hidden variables left | `KEEP` |
| Reason | In cmd-parse.y, a plain assignment calls environ_put(global_environ, \$1, 0), and environ_set unconditionally overwrites envent->flags with 0. Reassigning a %hidden variable without %hidden therefore removes ENVIRON_HIDDEN so the variable disappears from show-environment -gh and is exported to new processes. |
| Library | same as tmux. A configuration can reassign a hidden variable with a plain assignment to make it visible to new processes. |

### `find.active-session-unset`

| Quirk | @, {active} and {current} from an attached client leave the session unset |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0` |
| Client | attached to `$0` |
| Observe | `display-message -p -t @ '#{session_id}\|#{window_id}\|#{window_index}\|#{pane_id}'` |
| tmux prints | `\|@0\|0\|%0` |
| Exit status | 0 |
| Reason | For @, {active} and {current} from an attached client, cmd_find_target fills fs->wl, fs->wp and fs->w from c->session->curw but never assigns fs->s. cmd_display_message_exec then passes c = NULL and s = NULL to format_defaults, so #{session_id} expands to empty while window and pane fields expand normally. |
| Library | fixed. Resolving @, {active} or {current} from an attached client fills the attached session alongside its current link, window and active pane instead of leaving the session unset |
| Library prints | `$0\|@0\|0\|%0` |
| Record | [`differences-find.json`](../conformance/differences-find.json) |

### `find.active-server-exit`

| Quirk | Passing @, {active} or {current} to a session-type command from an attached client ends the server |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0` |
| Client | attached to `$0` |
| Observe | `list-windows -t @` |
| tmux | the server exits |
| Reason | cmd_find_target returns success with target->s == NULL for @, {active} and {current} from an attached client. Session-type commands such as list-windows pass target->s directly to sort_get_winlinks_session without checking for NULL, ending the server. |
| Library | fixed. Resolving @, {active} or {current} for a session-type command from an attached client supplies the attached session instead of leaving the session null and stopping the server |
| Recorded run | `new-session -d -s s0 -n w0`<br>`list-windows -t @ -F '#{session_id}'` |
| tmux there | error `server exited unexpectedly`<br>exit status 1 |
| Library there | `$0` |
| Record | [`differences-find.json`](../conformance/differences-find.json) |

### `find.tmux-pane-uses-current`

| Quirk | TMUX_PANE selects only the session, so an empty target resolves its current window and active pane |
| --- | --- |
| Setup | `new-session -d -s z0 -n w0`<br>`new-window -d -t '$0:1' -n w1`<br>`new-session -d -s a1 -n w2` |
| Environment | `TMUX_PANE=%1` |
| Observe | `display-message -p -t '' '#{session_id}\|#{window_index}\|#{pane_id}'` |
| tmux prints | `$0\|0\|%0` |
| Exit status | 0 |
| Reason | cmd_find_from_client reads TMUX_PANE via cmd_find_inside_pane only to choose a session containing that pane's window, then overwrites fs->wl, fs->w and fs->wp with fs->s->curw and its active pane. An empty target therefore resolves \$0:0.%0 rather than %1 (and not the newer session a1). |
| Library | same as tmux. Scripts can use TMUX_PANE to select a session while letting that session's current window and pane determine the target. |

### `find.pane-exact-literal`

| Quirk | A bare =name is not stripped as an exact-match prefix on a pane-type target |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0` |
| Observe | `select-pane -t =w0` |
| tmux prints | nothing |
| On standard error | `can't find pane: =w0` |
| Exit status | 1 |
| Reason | Without : or ., cmd_find_target assigns a bare target of type CMD_FIND_PANE to the pane part. Only the session and window parts strip a leading = and set exact-match flags, so =w0 stays literal even when pane lookup falls back to window and session lookup. |
| Library | same as tmux. Pane-target callers can depend on a bare leading equals sign remaining part of the name during fallback. |

### `find.bare-dollar-session-id`

| Quirk | A bare \$ is parsed as a session id instead of the highest-index window token |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0`<br>`new-window -d -t '$0:1' -n w1` |
| Observe | `list-panes -t '$' -F '#{window_index}'` |
| tmux prints | nothing |
| On standard error | `can't find session: $` |
| Exit status | 1 |
| Reason | When a target has no : or ., cmd_find_target routes any string starting with \$ to the session part before inspecting the command's target type. Bare \$ therefore fails in session_find_by_id_str, whereas :\$ reaches window lookup and selects the highest-index window. |
| Library | same as tmux. Scripts can rely on bare \$ being a session target and :\$ selecting the highest window index. |

### `find.double-link-ambiguous`

| Quirk | A window linked twice into one session makes its own exact name ambiguous |
| --- | --- |
| Setup | `new-session -d -s s0 -n dup`<br>`link-window -d -s '$0:0' -t '$0:1'` |
| Observe | `list-panes -t s0:=dup -F '#{window_index}'` |
| tmux prints | nothing |
| On standard error | `can't find window: dup` |
| Exit status | 1 |
| Reason | cmd_find_get_window_with_session iterates over winlinks rather than distinct windows and returns failure as soon as a second winlink has a matching window name, so linking @0 at both index 0 and index 1 makes s0:=dup ambiguous. |
| Library | same as tmux. A name can denote several slots for the same window, so scripts can depend on needing an index to choose one. |

### `find.exact-index-beats-name`

| Quirk | A numeric window name loses to the window at that index, even in exact mode |
| --- | --- |
| Setup | `new-session -d -s s0 -n first`<br>`new-window -d -t '$0:1' -n 0` |
| Observe | `list-panes -t s0:=0 -F '#{window_index}\|#{window_id}\|#{window_name}'` |
| tmux prints | `0\|@0\|first` |
| Exit status | 0 |
| Reason | cmd_find_get_window_with_session runs strtonum and winlink_find_by_index before the exact-name loop without checking CMD_FIND_EXACT_WINDOW, so s0:=0 resolves index 0 (first) rather than the window named 0 at index 1. |
| Library | same as tmux. Numeric targets can rely on window indexes taking precedence over numeric window names even in exact mode. |

### `find.pane-target-fallback`

| Quirk | A bare pane-type target that names no pane falls back to a window and then to a session |
| --- | --- |
| Setup | `new-session -d -s z0 -n w0`<br>`new-session -d -s a1 -n w1` |
| Observe | `display-message -p -t z0 '#{session_id}\|#{window_id}\|#{pane_id}'` |
| tmux prints | `$0\|@0\|%0` |
| Exit status | 0 |
| Reason | Without : or ., pane_only is 0. When z0 fails pane lookup in the default session a1, cmd_find_get_pane falls back to cmd_find_get_window with only=0, which misses in a1 and falls back to cmd_find_get_session, selecting session z0's current window and active pane. |
| Library | same as tmux. Callers can use a bare pane target to select a session or window via fallback. |

### `find.link-window-breaks-mark`

| Quirk | link-window on the marked window leaves a mark that no longer validates |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0`<br>`new-session -d -s s1 -n w1`<br>`select-pane -m -t '$0:0.%0'`<br>`link-window -d -s '$0:0' -t '$1:5'` |
| Observe | `list-windows -t '~'` |
| tmux prints | nothing |
| On standard error | `no marked target` |
| Exit status | 1 |
| Reason | server_link_window rewrites marked_pane.wl from srcwl to dstwl in \$1 without updating marked_pane.s from \$0. server_check_marked then fails cmd_find_valid_state because marked_pane.wl is not in marked_pane.s, so \~ reports no marked target. |
| Library | fixed. Adding a link to another session does not remove the marked link, so link-window keeps the mark on the original session and link instead of rewriting only the link pointer across sessions |
| Recorded run | `new-session -d -s s0 -n w0`<br>`new-session -d -s s1 -n w1`<br>`select-pane -m -t '$0:0.%0'`<br>`link-window -d -s '$0:0' -t '$1:5'`<br>`list-windows -t '~' -F '#{session_id}:#{window_index}:#{window_id}'` |
| tmux there | error `no marked target`<br>exit status 1 |
| Library there | `$0:0:@0` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json), [`differences-find.json`](../conformance/differences-find.json) |

### `find.large-offset-linear`

| Quirk | A large +N window offset is walked one step at a time up to INT_MAX |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0`<br>`new-window -d -t '$0:1' -n w1` |
| Observe | `list-panes -t s0:+100000001 -F '#{window_index}'` |
| tmux prints | `1` |
| Exit status | 0 |
| Reason | winlink_next_by_number walks the winlink tree one step per iteration in a for (; n > 0; n--) loop instead of reducing n modulo the window count, stalling proportionally to n up to INT_MAX before wrapping to window 1. |
| Library | same as tmux. The lookup's output and wraparound can stay the same even if an implementation computes the offset without walking each link. |

### `find.quiet-exits-zero`

| Quirk | A quiet lookup failure such as move-window -r -t nosuch exits 0 with nothing printed |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0` |
| Observe | `move-window -r -t nosuch` |
| tmux prints | nothing |
| Exit status | 0 |
| Reason | move-window -r resolves -t with CMD_FIND_QUIET. When nosuch is not found, cmd_find_target skips cmdq_error (reported = false in the model); because only cmdq_error sets c->retval = 1, a command client exits 0 with nothing printed even though move-window returns CMD_RETURN_ERROR. |
| Library | same as tmux. Scripts can depend on quiet target lookup failures leaving the command client's exit status at zero. |

### `find.fnmatch-utf8-bytes`

| Quirk | Pattern ?? matches a session named by one two-byte UTF-8 character |
| --- | --- |
| Setup | `new-session -d -s 'é' -n w0` |
| Observe | `list-windows -t '??' -F '#{session_id}\|#{session_name}'` |
| tmux prints | `$0\|é` |
| Exit status | 0 |
| Reason | tmux sets LC_CTYPE to UTF-8, so glibc fnmatch runs a wide-character pass first; when ?? fails against the single code point U+00E9, glibc falls through to a raw byte pass where ?? matches the two UTF-8 bytes c3 a9. |
| Library | same as tmux. Patterns in configurations can rely on the byte pass matching the bytes of a multibyte name. |

### `find.fnmatch-range-limit`

| Quirk | A bracket range in a pattern skips characters above U+00FF under tmux's locale |
| --- | --- |
| Setup | `new-session -d -s 'β' -n w0` |
| Observe | `list-windows -t '[α-ω]' -F '#{session_id}\|#{session_name}'` |
| tmux prints | nothing |
| On standard error | `can't find session: [α-ω]` |
| Exit status | 1 |
| Reason | tmux sets LC_CTYPE and LC_TIME but leaves LC_COLLATE at C. Under glibc's C collation table, code points above U+00FF have no collation weight and fail wide bracket ranges, so \[α-ω] fails to match β. |
| Library | same as tmux. Configurations can rely on the range matching rules of tmux's reference locale. |

### `find.position-top-border`

| Quirk | A position word on a border row picks the lower pane when pane-border-status is top |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 -x 80 -y 24`<br>`set-window-option -t s0:0 pane-border-status top`<br>`split-window -d -v -t %0` |
| Observe | `display-message -p -t left '#{pane_id}'` |
| tmux prints | `%1` |
| Exit status | 0 |
| Reason | Splitting an 80x24 window vertically with pane-border-status top places %0 at rows 1..11 and %1 at rows 13..23, with z-order \[%0, %1] fixed by creation order. left probes (0, 12), the border row between them; window_get_active_at prefers a pane's top border status line over the pane above it, selecting %1 instead of %0 (which left returns with pane-border-status off). |
| Library | same as tmux. A position word is a target-selection convention that scripts can use on a pane's top status border. |

### `find.canfail-partial-state`

| Quirk | A failed CMD_FIND_CANFAIL lookup leaves partial state that display-message pairs with a foreign pane |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0`<br>`new-window -d -t '$0:1' -n w1` |
| Observe | `display-message -p -t s0:1.%0 '#{session_id}\|#{window_id}\|#{window_index}\|#{pane_id}'` |
| tmux prints | `$0\|@1\|1\|%0` |
| Exit status | 0 |
| Reason | cmd_find_get_pane_with_window assigns fs->wp before checking wp->window == fs->w and leaves it set on failure. Because display-message uses CMD_FIND_CANFAIL, cmd_find_target returns 0 without clearing fs, pairing window @1 (index 1) with pane %0 from window 0. |
| Library | fixed. A failed can-fail lookup discards a pane from another window instead of leaving a partial state that pairs a window with a foreign pane |
| Library prints | `$0\|@1\|1\|%1` |
| Record | [`differences-find.json`](../conformance/differences-find.json) |

### `find.exact-window-maps-alias`

| Quirk | Exact window mode still expands special aliases such as {last} before exact lookup |
| --- | --- |
| Setup | `new-session -d -s s0 -n '{last}'` |
| Observe | `list-panes -t 's0:={last}' -F '#{window_index}'` |
| tmux prints | nothing |
| On standard error | `can't find window: !` |
| Exit status | 1 |
| Reason | cmd_find_target strips = and sets CMD_FIND_EXACT_WINDOW before running cmd_find_map_table, so {last} is still rewritten to ! and exact lookup searches for a window named ! instead of the window literally named {last}. |
| Library | same as tmux. Callers can rely on aliases being translated before exact window name lookup. |

### `find.exact-window-session-prefix`

| Quirk | A bare =name on a window target still falls back to non-exact session prefix matching |
| --- | --- |
| Setup | `new-session -d -s alphabet -n w0`<br>`new-session -d -s a1 -n w1` |
| Observe | `list-panes -t =alp -F '#{session_id}\|#{window_id}'` |
| tmux prints | `$0\|@0` |
| Exit status | 0 |
| Reason | A bare =alp on a window-type command strips = and sets only CMD_FIND_EXACT_WINDOW, not CMD_FIND_EXACT_SESSION. When no window named alp exists in the default session a1, cmd_find_get_window falls back to cmd_find_get_session without exact-session mode and prefix-matches session alphabet. |
| Library | same as tmux. Scripts can use a bare exact window target and rely on the subsequent session prefix fallback. |

### `find.double-sign-offset`

| Quirk | Window offsets accept a second sign such as ++2 because the suffix is parsed with strtonum |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0`<br>`new-window -d -t '$0:1' -n w1`<br>`new-window -d -t '$0:2' -n w2` |
| Observe | `list-panes -t s0:++2 -F '#{window_index}'` |
| tmux prints | `2` |
| Exit status | 0 |
| Reason | cmd_find_get_window_with_session strips only the first + or - and passes window + 1 to strtonum(1, INT_MAX), which skips leading whitespace and allows another leading +. Both ++2 and -+1 therefore succeed as offsets (and ID lookups such as '\$ +00' likewise succeed). |
| Library | same as tmux. Commands can rely on a leading plus sign or whitespace being accepted in the numeric suffix. |

### `options.builtin-scope-flags`

| Quirk | Built-in options silently ignore -s, -w, set-window-option and non-pane -p, and -gp picks the pane over -g |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-window-option escape-time 33`<br>`set-option -s -t $0 base-index 5`<br>`set-option -p -t %0 clock-mode-style 12`<br>`set-option -gp -t %0 allow-rename on` |
| Observe | `show-options -s escape-time ; show-options -t $0 base-index ; show-options -w -t @0 clock-mode-style ; show-options -p -t %0 allow-rename ; show-options -gw allow-rename` |
| tmux prints | `escape-time 33`<br>`base-index 5`<br>`clock-mode-style 12`<br>`allow-rename on`<br>`allow-rename off` |
| Exit status | 0 |
| Reason | options_scope_from_name switches solely on the option's table scope and never rejects mismatched -s, -w or -p flags; on WINDOW\|PANE entries it checks -p before -g, so -gp writes the pane tree and leaves global_w_options untouched. |
| Library | same as tmux. Configurations can use the same scope flags for several built-in options and rely on each option's own scope. |

### `options.failed-string-local`

| Quirk | A failed validation check on a string option leaves a new local entry on a child tree |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -t $0 status-left-style notastyle` |
| Observe | `show-options -t $0 status-left-style` |
| tmux prints | `status-left-style default` |
| Exit status | 0 |
| Reason | options_from_string writes the candidate locally before calling options_from_string_check, and on error restores the previous effective value with options_set_string instead of removing the newly created child entry. |
| Library | fixed. options_from_string (options.c:1304-1315) writes the local option before running options_from_string_check (including checkshell at tmux.c:98 for default-shell) and then restores the old string locally, leaving a new local override on a child tree; the library validates before mutating so a failed set leaves inheritance untouched |
| Recorded run | `new-session -d -s s0 cat -`<br>`set-option -t '$0' status-left-style notastyle`<br>`show-options -t '$0' status-left-style` |
| tmux there | `status-left-style default` |
| Library there | prints nothing |
| Record | [`differences-engine-options.json`](../conformance/differences-engine-options.json), [`differences-options.json`](../conformance/differences-options.json) |

### `options.failed-array-prefix`

| Quirk | A failed whole-array assignment leaves the array cleared with the valid items before the failing one |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -p -t %0 pane-colours green`<br>`set-option -p -t %0 pane-colours red,bogus,cyan` |
| Observe | `show-options -p -t %0 pane-colours` |
| tmux prints | `pane-colours[0] red` |
| Exit status | 0 |
| Reason | cmd_set_option_exec calls options_array_clear before options_array_assign inserts items one by one, so stopping on bogus leaves green erased and red stored at index 0. |
| Library | fixed. A rejected array assignment validates every item before committing so the previous array stays intact |
| Recorded run | `new-session -d -s s0 cat -`<br>`set-option -p -t %0 pane-colours green`<br>`set-option -p -t %0 pane-colours red,bogus,cyan`<br>`show-options -p -t %0 pane-colours` |
| tmux there | `pane-colours[0] red` |
| Library there | `pane-colours[0] green` |
| Record | [`differences-engine-options.json`](../conformance/differences-engine-options.json), [`differences-options.json`](../conformance/differences-options.json) |

### `options.append-unset-local`

| Quirk | set-option -a on an unset local option ignores the inherited value |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status-left GLOBAL`<br>`set-option -a -t $0 status-left CHILD` |
| Observe | `show-options -t $0 status-left` |
| tmux prints | `status-left CHILD` |
| Exit status | 0 |
| Reason | options_set_string checks options_get_only rather than options_get before concatenating the old string, so appending to a child tree with no local override writes only the new text. |
| Library | same as tmux. Configurations can append to an initially unset local option without copying its inherited prefix. |

### `options.malformed-key-uninit`

| Quirk | A malformed array key reads an uninitialised ambiguous flag and can print either ambiguous option or invalid option |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `set-option -s 'user-keys[]' a` |
| tmux prints | nothing |
| On standard error | `ambiguous option: user-keys[]` or `invalid option: user-keys[]` |
| Exit status | 1 |
| Reason | When options_parse rejects a malformed key such as user-keys\[] (or empty name ""), options_match returns NULL without writing \*ambiguous. cmd_set_option_exec and cmd_show_options_exec then branch on the uninitialised local variable ambiguous, so either ambiguous option: or invalid option: can appear (the pinned build prints ambiguous option: user-keys\[]; by contrast \[0] deterministically sets \*ambiguous = 1 via empty-prefix matching). |
| Library | fixed. A malformed array key reports invalid option deterministically instead of branching on an uninitialised flag |
| Recorded run | `new-session -d -s s0 cat -`<br>`set-option -s 'user-keys[]' a` |
| tmux there | error `ambiguous option: user-keys[]`<br>exit status 1 |
| Library there | error `invalid option: user-keys[]` |
| Record | [`differences-engine-options.json`](../conformance/differences-engine-options.json), [`differences-options.json`](../conformance/differences-options.json) |

### `options.unset-panes-exit`

| Quirk | set-option -U on a window scope with an unresolved target or no session ends the server |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `set-option -gwU -t @999 @ping` |
| tmux | the server exits |
| Reason | Because -g resolves to global_w_options (OPTIONS_TABLE_WINDOW) without requiring target->w, cmd_set_option_exec reaches TAILQ_FOREACH(loop, \&target->w->panes, entry) with target->w == NULL whenever -t fails to resolve (such as -gwU -t @999 @ping) or the server has no sessions (such as -gU allow-rename), ending the server. |
| Library | fixed. set-option -U on a window scope with no resolved window returns tmux's missing window error instead of ending the server |
| Recorded run | `new-session -d -s s0 cat -`<br>`set-option -gwU -t @999 @ping` |
| tmux there | error `server exited unexpectedly`<br>exit status 1 |
| Library there | error `no such window: @999` |
| Record | [`differences-engine-options.json`](../conformance/differences-engine-options.json), [`differences-options.json`](../conformance/differences-options.json) |

### `options.user1000-truncated`

| Quirk | Key User1000 is accepted and printed truncated as User100 |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g prefix User1000` |
| Observe | `show-options -g prefix` |
| tmux prints | `prefix User100` |
| Exit status | 0 |
| Reason | key_string_search_table accepts User0 through User1000 via sscanf("User%u") (which also ignores trailing text such as User1000tail), but key_string_lookup_key formats the name into char tmp\[8], truncating User1000 to seven bytes plus NUL. |
| Library | fixed. list-keys prints User1000 in full instead of truncating it to User100 in key-string.c's 8-byte buffer |
| Recorded run | `bind-key -T demo User1000 list-sessions`<br>`list-keys -T demo -F '#{key_string}' User1000` |
| tmux there | `User100` |
| Library there | `User1000` |
| Record | [`differences-engine-keys.json`](../conformance/differences-engine-keys.json), [`differences-engine-options.json`](../conformance/differences-engine-options.json), [`differences-options.json`](../conformance/differences-options.json) |

### `options.gray50-rounds-down`

| Quirk | Colour gray50 rounds down to #7f7f7f instead of #808080 |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status-bg gray50` |
| Observe | `show-options -g status-bg` |
| tmux prints | `status-bg #7f7f7f` |
| Exit status | 0 |
| Reason | colour_byname computes round(2.55 \* n) in IEEE-754 double, where 2.55 \* 50 is 127.49999999999999 and rounds to 127 (#7f7f7f) rather than 128 (#808080); gray90 similarly rounds down to #e5e5e5. |
| Library | same as tmux. Configurations and scripts can rely on the exact RGB values associated with gray50 and related colour names. |

### `options.default-size-glob`

| Quirk | default-size checks only the glob \[0-9]\*x\[0-9]\* and accepts values such as 0foox0bar |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g default-size 0foox0bar` |
| Observe | `show-options -g default-size` |
| tmux prints | `default-size 0foox0bar` |
| Exit status | 0 |
| Reason | options-table.c validates default-size only with fnmatch("\[0-9]\*x\[0-9]\*", value, 0), so any non-digit text after the leading digits of either side is accepted. |
| Library | same as tmux. Configurations can rely on lenient default-size validation and inspect the value as supplied. |

### `options.default-shell-dir`

| Quirk | default-shell accepts an executable directory such as /tmp |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g default-shell /tmp` |
| Observe | `show-options -g default-shell` |
| tmux prints | `default-shell /tmp` |
| Exit status | 0 |
| Reason | checkshell verifies only that the path starts with /, its basename is not tmux, and access(path, X_OK) == 0, without checking S_ISREG, so searchable directories such as /tmp pass. |
| Library | same as tmux. Configuration code can rely on default-shell accepting a searchable directory at assignment time. |

### `options.show-colour-hash`

| Quirk | show-options prints #rrggbb colour options unquoted, so reparsing treats # as a comment |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status-bg #112233` |
| Observe | `show-options -g status-bg` |
| tmux prints | `status-bg #112233` |
| Exit status | 0 |
| Reason | OPTIONS_TABLE_COLOUR options (status-bg, status-fg, pane-colours) have option_is_string = 0, so SHOW_OPTIONS_TEMPLATE skips #{q/a:option_value}. Reparsing set-option -g status-bg #112233 as a command treats #112233 as a comment and fails with empty value. |
| Library | same as tmux. Scripts can consume the unquoted colour field from show-options. |

### `options.show-command-semi`

| Quirk | show-options prints command options unquoted, so a semicolon in the value splits commands on reparse |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -s default-client-command 'display-message a ; list-sessions'` |
| Observe | `show-options -s default-client-command` |
| tmux prints | `default-client-command display-message a ; list-sessions` |
| Exit status | 0 |
| Reason | OPTIONS_TABLE_COMMAND options have option_is_string = 0, so SHOW_OPTIONS_TEMPLATE emits cmd_list_print verbatim without #{q/a:option_value}. Reparsing the line as set-option splits on ;, rejects set-option with too many arguments and executes list-sessions. |
| Library | same as tmux. Scripts can read the unquoted command list printed by show-options. |

### `options.unset-panes-with-o`

| Quirk | set-option -Uo fails with already set on a set option, whereas -uo succeeds |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -w -t @0 allow-rename on` |
| Observe | `set-option -Uo -w -t @0 allow-rename` |
| tmux prints | nothing |
| On standard error | `already set: allow-rename` |
| Exit status | 1 |
| Reason | cmd_set_option_exec guards the -o check with !args_has(args, 'u') \&\& args_has(args, 'o') and omits !args_has(args, 'U'), so unsetting window and pane overrides with -Uo is blocked whenever the option is already set. |
| Library | same as tmux. Scripts can rely on the error and status for an already-set option when combining -U with -o. |

### `options.show-scalar-index`

| Quirk | show-options accepts an array subscript on a scalar option and prints it with the normalised key |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `show-options -s 'escape-time[007]'` |
| tmux prints | `escape-time[7] 10` |
| Exit status | 0 |
| Reason | cmd_show_options_exec never checks options_is_array when array_key is non-NULL, and options_to_string ignores key on non-array entries, so show-options prints the scalar value under the normalised subscript while set-option rejects it with not an array:. |
| Library | same as tmux. Scripts can use array-key syntax in a read of a scalar option and consume the normalized key in the output. |

### `options.empty-array-star`

| Quirk | An inherited empty array prints without \* on single-option show-options -A and with \* in a full -A listing |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `show-options -pA -t %0 pane-colours ; show-options -pA -t %0` |
| tmux prints | `pane-colours`<br>`cursor-colour* ''`<br>`cursor-style* default`<br>`allow-passthrough* off`<br>`allow-rename* off`<br>`allow-set-title* on`<br>`alternate-screen* on`<br>`copy-mode-position-format* "#[align=right]#{t/p:top_line_time}#{?#{e\|>:#{top_line_time},0}, ,}[#{copy_position}/#{copy_position_limit}]#{?search_timed_out, (timed out),#{?search_count, (#{search_count}#{?search_count_partial,+,} results),}}"`<br>`pane-active-border-style* "fg=#{?pane_modal_flag,themeblue,#{?pane_marked,thememagenta,#{?synchronize-panes,themered,#{?pane_in_mode,themeyellow,themegreen}}}}"`<br>`pane-border-format* "#{?pane_active,#[reverse],}#{pane_index}#[default] \"#{pane_title}\"#{?#{mouse},#[align=right]#[range=control\|7][#{?#{pane_floating_flag},t,f}]#[norange]#[range=control\|8][#{?#{window_zoomed_flag},u,z}]#[norange]#[range=control\|9][x]#[norange],}"`<br>`pane-border-lines* single`<br>`pane-border-status* off`<br>`pane-border-style* fg=themelightgrey`<br>`pane-colours*`<br>`pane-scrollbars-style* bg=themedarkgrey,fg=themelightgrey,width=1,pad=0`<br>`remain-on-exit* off`<br>`remain-on-exit-format* "Pane is dead (#{?#{!=:#{pane_dead_status},},status #{pane_dead_status},}#{?#{!=:#{pane_dead_signal},},signal #{pane_dead_signal},}, #{t:pane_dead_time})"`<br>`scroll-on-clear* on`<br>`switch-mode-match-style* "bg=cyan fg=black"`<br>`synchronize-panes* off`<br>`tree-mode-preview-format* "#{?pane_format,#{pane_index}:#{pane_title},#{window_index}:#{window_name}}"`<br>`window-active-style* default`<br>`window-style* default` |
| Exit status | 0 |
| Reason | cmd_show_options_exec clears print_parent when a named option is an empty array, so single-option lookup prints pane-colours, whereas cmd_show_options_all passes parent = 1 unconditionally and prints pane-colours\*. |
| Library | same as tmux. Scripts can distinguish an inherited empty array in full and single-option listings using the existing asterisk convention. |

### `options.hex-key-unicode`

| Quirk | Hex ASCII key 0x20 encodes as a Unicode key and prints as a raw space instead of Space |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g prefix 0x20` |
| Observe | `show-options -g prefix` |
| tmux prints | `prefix  ` |
| Exit status | 0 |
| Reason | key_string_lookup_string routes 0x.. values >= 32 through wctomb and utf8_from_data, tagging them as Unicode keys so key_string_lookup_key prints the raw byte instead of the table name Space (and 0x7f prints raw DEL instead of C-?, while sscanf("%x") also ignores trailing junk like 0x41xyz). |
| Library | same as tmux. Scripts can intentionally choose hexadecimal key syntax and depend on its distinct key value and printed representation. |

### `options.caret-key-lower`

| Quirk | Short ^A key syntax lowercases letters to C-a, unlike C-A |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g prefix ^A`<br>`set-option -g prefix2 C-A` |
| Observe | `show-options -g prefix ; show-options -g prefix2` |
| tmux prints | `prefix C-a`<br>`prefix2 C-A` |
| Exit status | 0 |
| Reason | For any two-byte ^\<c> string, key_string_lookup_string returns tolower(c)\|KEYC_CTRL directly, lowercasing uppercase letters unlike C-\<c> and also accepting control bytes such as ^\\x01 (printed as C-\[SOH]). |
| Library | same as tmux. Configurations can rely on caret syntax lowercasing the key and on C-A remaining distinct. |

### `options.show-all-user-skip`

| Quirk | Full show-options -A omits inherited @ user options even though single-option -A prints them with \* |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -gw @u glob` |
| Observe | `show-options -pA -t %0 @u ; show-options -pA -t %0` |
| tmux prints | `@u* glob`<br>`cursor-colour* ''`<br>`cursor-style* default`<br>`allow-passthrough* off`<br>`allow-rename* off`<br>`allow-set-title* on`<br>`alternate-screen* on`<br>`copy-mode-position-format* "#[align=right]#{t/p:top_line_time}#{?#{e\|>:#{top_line_time},0}, ,}[#{copy_position}/#{copy_position_limit}]#{?search_timed_out, (timed out),#{?search_count, (#{search_count}#{?search_count_partial,+,} results),}}"`<br>`pane-active-border-style* "fg=#{?pane_modal_flag,themeblue,#{?pane_marked,thememagenta,#{?synchronize-panes,themered,#{?pane_in_mode,themeyellow,themegreen}}}}"`<br>`pane-border-format* "#{?pane_active,#[reverse],}#{pane_index}#[default] \"#{pane_title}\"#{?#{mouse},#[align=right]#[range=control\|7][#{?#{pane_floating_flag},t,f}]#[norange]#[range=control\|8][#{?#{window_zoomed_flag},u,z}]#[norange]#[range=control\|9][x]#[norange],}"`<br>`pane-border-lines* single`<br>`pane-border-status* off`<br>`pane-border-style* fg=themelightgrey`<br>`pane-colours*`<br>`pane-scrollbars-style* bg=themedarkgrey,fg=themelightgrey,width=1,pad=0`<br>`remain-on-exit* off`<br>`remain-on-exit-format* "Pane is dead (#{?#{!=:#{pane_dead_status},},status #{pane_dead_status},}#{?#{!=:#{pane_dead_signal},},signal #{pane_dead_signal},}, #{t:pane_dead_time})"`<br>`scroll-on-clear* on`<br>`switch-mode-match-style* "bg=cyan fg=black"`<br>`synchronize-panes* off`<br>`tree-mode-preview-format* "#{?pane_format,#{pane_index}:#{pane_title},#{window_index}:#{window_name}}"`<br>`window-active-style* default`<br>`window-style* default` |
| Exit status | 0 |
| Reason | cmd_show_options_all walks only options_first(oo) for user options and never traverses oo->parent, whereas single-option lookup with -A calls options_get and prints @u\* glob. |
| Library | same as tmux. Scripts can use a full listing for locally defined user options and a named lookup to read inheritance. |

### `options.show-missing-key`

| Quirk | show-options on a missing array key exits 0 and prints a trailing space for colour arrays or '' for string arrays |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `show-options -gw 'pane-colours[99]' ; show-options -s 'user-keys[99]'` |
| tmux prints | `pane-colours[99] `<br>`user-keys[99] ''` |
| Exit status | 0 |
| Reason | When options_array_item finds no entry for the requested key, options_to_string returns an empty string while cmd_show_options_print keeps has_value = 1, producing a trailing space for non-string arrays and '' for string arrays. |
| Library | same as tmux. Scripts can rely on a successful read of a missing array item printing an empty value. |

### `options.style-unknown-range`

| Quirk | style_parse accepts unknown range= kinds such as range=unknown\|stuff |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status-style 'range=unknown\|stuff'` |
| Observe | `show-options -g status-style` |
| tmux prints | `status-style range=unknown\|stuff` |
| Exit status | 0 |
| Reason | In style_parse, the if/else-if chain over range= kinds has no trailing else goto error, so any unrecognised kind (unless followed by an empty argument after \|) is silently accepted. |
| Library | same as tmux. Existing styles may contain unrecognized range kinds and rely on those tokens being accepted. |

### `options.style-format-skip`

| Quirk | Any #{ substring in a style or colour option bypasses validation completely |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status-style 'notastyle#{'` |
| Observe | `show-options -g status-style` |
| tmux prints | `status-style "notastyle#{"` |
| Exit status | 0 |
| Reason | options_from_string_check guards both style_parse and style_parse_colour with strstr(value, "#{") == NULL, so even invalid text with an unclosed #{ is accepted without validation. |
| Library | same as tmux. Configurations can defer validation of styles that contain a format expression. |

### `options.monitor-target-junk`

| Quirk | set-hook -B accepts trailing garbage after a pane or window id in its target field |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-hook -g -B '@mon:%0junk:tail' 'display-message ok'` |
| Observe | `show-hooks -g -B` |
| tmux prints | `@mon:%0:tail` |
| Exit status | 0 |
| Reason | monitor_parse parses %\<id> and @\<id> targets with sscanf("%%%d") and sscanf("@%d") without checking for trailing bytes, so %0junk is accepted and normalised to %0. |
| Library | same as tmux. Configurations can rely on the numeric prefix being accepted as a monitor target despite a trailing suffix. |

### `options.choice-omit-local`

| Quirk | Omitting the value on a choice option at index 2 or higher writes a local copy of the inherited choice |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g status 3`<br>`set-option -t $0 status` |
| Observe | `show-options -t $0 status` |
| tmux prints | `status 3` |
| Exit status | 0 |
| Reason | When value is NULL, options_from_string_choice toggles indices 0 and 1, leaves any index >= 2 unchanged, and still calls options_set_number on the target tree, creating a local override holding the inherited value. |
| Library | same as tmux. Scripts can use a value-free choice assignment to copy a higher inherited choice into local state. |

### `options.user-hook-hidden`

| Quirk | Registering @name with set-hook permanently hides any @name option on every tree from show-options without -H |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -t $0 @ev local`<br>`set-option -t $0 @other keep`<br>`set-hook -g @ev 'display-message ok'`<br>`set-hook -gu @ev` |
| Observe | `show-options -t $0` |
| tmux prints | `@other keep` |
| Exit status | 0 |
| Reason | set-hook adds @ev to the global hooks_events list via hooks_add_event and never removes it on unset, so cmd_show_options_all treats @ev as a user hook on every option tree and omits it unless -H is given. |
| Library | same as tmux. Scripts can use hook registration and the -H flag to control whether a user option appears in listings. |

### `format.display-message-strftime-prepass`

| Quirk | display-message -p runs strftime before scanning formats, collapsing %% even inside #{l:...} |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @pct '%%'` |
| Observe | `display-message -p '#{l:%%}\|#{T;E:@pct}' ; list-panes -t '$0:0' -F '#{l:%%}\|#{T;E:@pct}'` |
| tmux prints | `%\|%`<br>`%%\|%%` |
| Exit status | 0 |
| Reason | cmd_display_message_exec expands through format_expand_time, which sets FORMAT_EXPAND_TIME and passes the raw template through strftime before scanning for #{...}. Under display-message -p, %% becomes % even inside #{l:...}, and E inherits FORMAT_EXPAND_TIME on rescans, whereas list-panes -F uses plain format_expand where both remain %%. |
| Library | same as tmux. Formats can depend on display-message doing time expansion before it interprets literal and rescan modifiers. |

### `format.reentrant-loop-static-array`

| Quirk | Nesting a same-kind loop overwrites sort.c's static array and corrupts the outer iteration |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`new-window -d -t '$0:1' -n w1 'sleep 300'` |
| Observe | `display-message -p -t '$0' '#{W:#I(#{Wr:#I}) }'` |
| tmux prints | `0(10) 0(10) ` |
| Exit status | 0 |
| Reason | sort_get_winlinks_session returns a pointer to a function-static array that the outer W loop keeps indexing while the inner Wr loop runs. Wr sorts that same array in place into \[1, 0], so the outer loop reads index 0 (window 0) on its first step and index 1 (now also window 0) on its second step, skipping window 1. |
| Library | fixed. Each nested loop keeps its own iteration state instead of overwriting a shared static sort array. |
| Library prints | `0(10) 1(10) ` |
| Record | [`differences-format.json`](../conformance/differences-format.json) |

### `format.chained-loop-shared-sort`

| Quirk | Chained loop modifiers share one sort_crit, letting another loop's sort flags sort the winner |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`split-window -d -t '%0' 'sleep 300'`<br>`split-window -d -t '%0' 'sleep 300'`<br>`select-pane -t '%0'`<br>`select-pane -t '%2'`<br>`select-pane -t '%1'` |
| Observe | `display-message -p -t '$0:0' '#{P;Lt:#D;}\|#{P;Ltr:#D;}'` |
| tmux prints | `%0;%2;%1;\|%1;%2;%0;` |
| Exit status | 0 |
| Reason | format_replace stores every loop modifier's order and reversed flag into the same sort_crit struct, then dispatches loops in fixed precedence order. In #{P;Lt:...}, Lt overwrites sort_crit to SORT_ACTIVITY before P runs, sorting panes by active_point even though P accepts no t flag of its own. |
| Library | same as tmux. Existing chained modifiers can rely on the trailing loop's sort flags and the fixed loop precedence. |

### `format.trim-odd-hashes-marker`

| Quirk | Left truncation rewrites odd hash runs to even runs and appends the marker without truncating |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @h '###x'` |
| Observe | `display-message -p '#{=/9/!/:@h}'` |
| tmux prints | `####x!` |
| Exit status | 0 |
| Reason | format_leading_hashes gives ### a display width of 2 cells, and format_trim_left emits two '#' bytes per kept cell whenever n > 1, turning ###x (width 3, under limit 9) into ####x. format_replace then tests strcmp(new, value) != 0 to decide whether truncation occurred and appends the ! marker anyway. |
| Library | same as tmux. Formats can depend on the existing hash rewriting and marker output even when the width fits. |

### `format.trim-detaches-combining-mark`

| Quirk | Truncation separates zero-width combining marks from their base character |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @c 'éx'` |
| Observe | `display-message -p '#{=1:@c}\|#{=-1:@c}'` |
| tmux prints | `e\|́x` |
| Exit status | 0 |
| Reason | format_trim_left stops as soon as width reaches limit, so after taking the 1-cell base 'e' it never reads the following 0-cell U+0301 combining acute. format_trim_right checks width >= skip before emitting each code point, so with skip = 1 it skips 'e' (width 0 -> 1) and emits the orphaned U+0301 (width 1 >= 1) before 'x'. |
| Library | same as tmux. Existing formats can depend on the precise byte slices returned when trimming text with combining marks. |

### `format.bad-utf8-width-trim-asymmetry`

| Quirk | Invalid UTF-8 is consumed differently by format_width, format_trim_left and format_trim_right |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`run-shell -C 'set-option -s @bad "\302A!"'` |
| Observe | `display-message -p '#{w:@bad}\|#{=1:@bad}\|#{=1;n:@bad}\|#{=-1;n:@bad}'` |
| tmux prints | `1\|A\|1\|3` |
| Exit status | 0 |
| Reason | On the invalid lead byte 0xc2 followed by 'A!', format_width does not rewind after utf8_append fails on 'A', consuming both bytes at width 0 and counting only '!' (width 1). format_trim_left does rewind on failure, skipping 0xc2 and keeping 'A'. format_trim_right first calls format_width, sees 1 \<= 1, and returns the raw bytes untouched. |
| Library | same as tmux. Each width or trim operation has observable behavior on malformed bytes, and it is unclear which common interpretation scripts would expect. |

### `format.pad-counts-style-bytes`

| Quirk | Padding p measures raw byte width including #\[...] style escapes while w and = ignore them |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @s '#[fg=red]AB#[default]C'` |
| Observe | `display-message -p '#{w:@s}\|#{p10:@s}\|#{p25:@s}'` |
| tmux prints | `3\|#[fg=red]AB#[default]C\|#[fg=red]AB#[default]C   ` |
| Exit status | 0 |
| Reason | format_replace passes the expanded string directly to utf8_padcstr/utf8_rpadcstr, which measure width with utf8_cstrwidth instead of format_width. Because #\[fg=red]AB#\[default]C is 22 printable ASCII bytes (though only 3 display cells), p10 adds no padding and p25 adds only 3 spaces. |
| Library | same as tmux. Formats can rely on padding counting inline style text and width measurement excluding it. |

### `format.unclosed-style-zero-width`

| Quirk | An unclosed #\[ collapses format_width to zero and prevents right truncation |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @b 'A#[bad'` |
| Observe | `display-message -p '#{w:@b}\|#{=-1:@b}\|#{=/2/!/:@b}'` |
| tmux prints | `0\|A#[bad\|A!` |
| Exit status | 0 |
| Reason | When format_skip finds no closing ']' for #\[bad, format_width returns 0 immediately, discarding the width already counted for 'A'. format_trim_right therefore sees total_width (0) \<= limit (1) and returns A#\[bad untouched, while format_trim_left breaks before #\[bad and appends the ! marker. |
| Library | same as tmux. Formats can rely on the reported width and truncation of an unterminated style marker. |

### `format.arithmetic-negative-precision`

| Quirk | Arithmetic e accepts negative precision and emits six decimal places even in integer mode |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p '#{e/+//-1:1,2}\|#{e/+/f/-1:1,2}'` |
| tmux prints | `3.000000\|3.000000` |
| Exit status | 0 |
| Reason | format_replace_expression parses precision with strtonum(-100, 100) into a u_int and passes it to xasprintf("%.\*f", prec, ...). Under glibc, a negative '\*' precision is treated as omitted and defaults to 6 fractional digits even without the f flag. |
| Library | same as tmux. Formats can rely on negative precision being accepted and producing six fractional digits. |

### `format.arithmetic-epsilon-gap`

| Quirk | Floating-point e/== and e/!= both return 0.00 when the operands differ by exactly 1e-9 |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p '#{e/==/f:0,0.000000001}\|#{e/!=/f:0,0.000000001}'` |
| tmux prints | `0.00\|0.00` |
| Exit status | 0 |
| Reason | format_replace_expression evaluates EQUAL as fabs(mleft - mright) \< 1e-9 and NOT_EQUAL as fabs(mleft - mright) > 1e-9. At an exact IEEE-754 difference of 1e-9, neither strict inequality holds, so both comparisons yield 0.00. |
| Library | same as tmux. Formats can depend on the exact comparison thresholds, including the case where both comparisons return zero. |

### `format.arithmetic-div-by-zero`

| Quirk | Arithmetic e does not guard division by zero, printing inf, -nan, or INT64_MIN |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p '#{e@/@f:1,0}\|#{e@/@:1,0}\|#{e@/@f:0,0}'` |
| tmux prints | `inf\|-9223372036854775808\|-nan` |
| Exit status | 0 |
| Reason | format_replace_expression divides doubles directly without checking for a zero divisor. In float mode this prints inf or -nan; in integer mode (double)(long long)(1.0 / 0.0) invokes C undefined behaviour and yields -9223372036854775808 on x86_64. |
| Library | same as tmux. Floating-point nonfinite output can be used in formats, while the registry marks the mixed case outside and the integer conversion fits none of the specified fix rules cleanly. |

### `format.strip-drops-hashes-and-trailing`

| Quirk | format_strip on t/f strips every # in a run before a delimiter and strips a trailing # |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @ts '1704110400'`<br>`set-option -s @df '%Y##,%m#'` |
| Environment | `TZ=UTC` |
| Observe | `list-panes -t '$0:0' -F '#{t/f/#{@df}/:@ts}'` |
| tmux prints | `2024,01` |
| Exit status | 0 |
| Reason | format_strip tests strchr(",#{}:", s\[1]) != NULL without excluding s\[1] == '\\0' and advances by one byte instead of two. At depth 0, every '#' before ',' is dropped rather than unescaped in pairs, and a trailing '#' matches the NUL terminator of ",#{}:" and is stripped too. |
| Library | fixed. A terminal hash in a custom time pattern has no following escape byte, so it is kept instead of matching a C string terminator. |
| Library prints | `2024,01#` |
| Record | [`differences-format.json`](../conformance/differences-format.json) |

### `format.literal-escaped-close-truncates`

| Quirk | A trailing # before } in #{l:...} escapes the closing brace and truncates the outer scan |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p 'pre#{l:x##}\|#{l:x#}post'` |
| tmux prints | `prex#\|` |
| Exit status | 0 |
| Reason | format_skip1 finds the closing '}' of #{...} before modifiers are parsed, so even inside #{l:...} the sequence #} is consumed as an escaped brace. #{l:x#} therefore leaves #{ unterminated and format_expand1 breaks out of its loop, dropping the rest of the format. |
| Library | same as tmux. Formats can rely on a hash escaping a closing brace during the outer scan, including inside a literal body. |

### `format.modifier-args-expand-before-rollback`

| Quirk | An unknown modifier rolls back the prefix and falls back to inner-template expansion |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p '#{=/#{S:#W}/;Z:ok}'` |
| tmux prints | `=/w0/;Z:ok` |
| Exit status | 0 |
| Reason | format_build_modifiers parses and expands each modifier argument before reaching the invalid modifier Z, then discards the modifier list and leaves copy pointing to the whole key. Because copy contains '#{', format_replace falls through to format_expand1(copy), expanding #{S:#W} a second time and emitting =/w0/;Z:ok. |
| Library | same as tmux. Formats can rely on the existing fallback text after an unknown modifier. |

### `format.regsub-zero-length-skips-start`

| Quirk | s substitution skips a zero-length match at offset 0 but matches the empty end of string |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @w 'Ababa'` |
| Observe | `display-message -p '#{s/b*/X/:@w}'` |
| tmux prints | `AXaXaX` |
| Exit status | 0 |
| Reason | In regsub, empty starts at 0 and last starts at 0, so a zero-length match at start == 0 hits the else branch, skips one character without emitting the replacement, and sets empty = 1. At end of string after the trailing 'a', start != last so the empty match emits a trailing X. |
| Library | same as tmux. Scripts can rely on the substitution engine's boundary rules for zero-length matches. |

### `format.style-default-keeps-align`

| Quirk | #\[default] resets colours and attributes but preserves align=, unlike #\[noalign] |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @sd '#[align=centre]a#[default]bc'`<br>`set-option -s @sn '#[align=centre]a#[noalign]bc'` |
| Observe | `display-message -p '#{mp:a,#{@sd}}\|#{mp:a,#{@sn}}'` |
| tmux prints | `0\|2` |
| Exit status | 0 |
| Reason | In style_parse, the default keyword restores fg, bg, us, attr, flags and link from base without touching sy->align; only noalign resets sy->align to style_default.align. In #{mp:...}, bc therefore stays centred with a after #\[default] (placing a at column 0) but shifts left after #\[noalign] (moving a to column 2). |
| Library | same as tmux. Formats can use default to reset colours and attributes while keeping their current alignment. |

### `format.conditional-self-expansion-false`

| Quirk | A conditional treats an expanded condition as false when its output equals the condition text |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @s '#{@s}'` |
| Observe | `display-message -p '#{@s}\|#{?#{@s},Y,N}'` |
| tmux prints | `#{@s}\|N` |
| Exit status | 0 |
| Reason | When format_find does not find the condition string as a variable name, format_replace expands it and checks strcmp(found, condition) == 0 to detect unexpanded bare words. Any template whose non-empty expansion happens to equal its own source text, such as #{@s} when @s is "#{@s}", trips that check and evaluates as false. |
| Library | same as tmux. An equality-based fallback affects conditional output, and it is unclear how to change it without changing how bare words evaluate. |

### `format.inner-template-skips-lookup-mods`

| Quirk | Lookup modifiers b, d, q and t are silently ignored when the body contains #{ |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'`<br>`set-option -s @p '/one/two/file.txt'` |
| Observe | `display-message -p '#{b:@p}\|#{b:#{@p}}\|#{qs:@p}\|#{qs:#{@p}}'` |
| tmux prints | `file.txt\|/one/two/file.txt\|'/one/two/file.txt'\|/one/two/file.txt` |
| Exit status | 0 |
| Reason | b, d, q and t are applied inside format_find rather than in the postprocessing stage of format_replace. When copy contains '#{', format_replace takes the inner-template branch (format_expand1) and never calls format_find, so those modifiers have no effect. |
| Library | same as tmux. Formats can rely on lookup-only modifiers having no effect when their body is an inner template. |

### `format.literal-unescape-brace-depth`

| Quirk | format_unescape decrements brace depth on #} inside nested #{...} and unescapes later escapes |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 'sleep 300'` |
| Observe | `display-message -p '#{l:a#{b#}c##d}e}'` |
| tmux prints | `a#{b#}c#d}e` |
| Exit status | 0 |
| Reason | In format_unescape, when brackets > 0 the '#}' escape is not skipped as a two-byte pair; '#' is emitted and the loop proceeds to '}', where it decrements brackets back to 0. Subsequent escapes inside the same nested #{...}, such as '##', are then unescaped at depth 0. |
| Library | same as tmux. The handling of escaped braces changes the bytes produced by literal formats, and those bytes can be used by scripts. |

### `env.show-g-rejects-missing-t`

| Quirk | show-environment -g fails when -t names a missing session, whereas set-environment -g ignores -t |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-environment -g -t missing A 1` |
| Observe | `show-environment -g -t missing A` |
| tmux prints | nothing |
| On standard error | `no such session: missing` |
| Exit status | 1 |
| Reason | cmd_show_environment_exec rejects a non-null -t whose target->s is NULL before checking -g, whereas cmd_set_environment_exec checks -g first and skips session validation when -g is set. |
| Library | same as tmux. Scripts can depend on show-environment validating an explicit target even for a global read. |

### `env.setenv-g-at-writes-and-fails`

| Quirk | set-environment -g -t @ without a client reports no current client yet still writes the global variable and exits 1 |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `set-environment -g -t @ X 1 ; show-environment -g X` |
| tmux prints | `X=1` |
| On standard error | `no current client` |
| Exit status | 1 |
| Reason | Because set-environment sets CMD_FIND_CANFAIL, cmd_find_target prints no current client (setting c->retval = 1) when resolving -t @ without an attached client, then still invokes cmd_set_environment_exec, which ignores target->s under -g, writes X=1, and returns CMD_RETURN_NORMAL so the following command still runs. |
| Library | fixed. set-environment -g -t @ without a client fails target resolution, so the library returns no current client, stops the group and leaves the global environment unchanged |
| Recorded run | `new-session -d -s s0 sleep 300`<br>`set-environment -g -t @ X 1 ';' show-environment -g X` |
| tmux there | `X=1`<br>error `no current client`<br>exit status 1 |
| Library there | error `no current client` |
| Record | [`differences-engine-stores.json`](../conformance/differences-engine-stores.json), [`differences-stores.json`](../conformance/differences-stores.json) |

### `env.setenv-h-r-preserves-hidden`

| Quirk | set-environment -hr leaves a new removed entry visible, while -r keeps an existing hidden entry hidden |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-environment -ghr NEW_RM`<br>`set-environment -gh HID 1`<br>`set-environment -gr HID` |
| Observe | `show-environment -g NEW_RM ; show-environment -gh HID` |
| tmux prints | `-NEW_RM`<br>`-HID` |
| Exit status | 0 |
| Reason | cmd_set_environment_exec ignores -h on the -r branch and calls environ_clear, which sets flags = 0 on a newly allocated tombstone (making NEW_RM visible without -h) and leaves flags untouched on an existing entry (keeping HID hidden as -HID under -h). |
| Library | same as tmux. Configurations can depend on removal preserving an existing hidden flag while a new tombstone starts visible. |

### `env.show-wrong-visibility-silent`

| Quirk | show-environment on a named variable with the wrong -h flag exits 0 with no output |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-environment -gh SECRET val` |
| Observe | `show-environment -g SECRET` |
| tmux prints | nothing |
| Exit status | 0 |
| Reason | cmd_show_environment_exec only emits unknown variable when environ_find returns NULL; when the entry exists with opposing ENVIRON_HIDDEN visibility, cmd_show_environment_print returns early without printing and the command succeeds. |
| Library | same as tmux. Scripts can rely on the wrong visibility flag yielding no output and success for an existing variable. |

### `env.update-unmatched-wildcard-clear`

| Quirk | An unmatched wildcard in update-environment inserts a literal wildcard tombstone into the session environment |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-option -g update-environment 'NO_SUCH_*'`<br>`new-session -d -s s1 'sleep 300'` |
| Observe | `show-environment -t s1 'NO_SUCH_*'` |
| tmux prints | `-NO_SUCH_*` |
| Exit status | 0 |
| Reason | When no client environment variable matches an update-environment pattern via fnmatch, environ_update calls environ_clear(dst, ov->string) with the literal pattern string, recording a cleared entry named NO_SUCH\_\*. |
| Library | same as tmux. A session's environment can rely on a missing update pattern producing a tombstone named by that pattern. |

### `buffers.clean-name-doubles-backslash`

| Quirk | Setting a buffer with a backslash in its name stores doubled backslashes, breaking lookup by the original name |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-buffer -b 'a\b' hi` |
| Observe | `list-buffers -F '#{buffer_name}' ; show-buffer -b 'a\b'` |
| tmux prints | `a\\b` |
| On standard error | `no buffer a\b` |
| Exit status | 1 |
| Reason | paste_set runs the buffer name through clean_name, which calls utf8_stravis with VIS_OCTAL\|VIS_CSTYLE\|VIS_TAB\|VIS_NL and escapes every backslash into \\\\; later lookups via paste_get_name compare verbatim against the escaped stored name. |
| Library | same as tmux. Buffer scripts can use the escaped stored name listed by tmux for subsequent lookups. |

### `buffers.empty-data-skips-validation`

| Quirk | set-buffer with empty data succeeds silently even with an empty buffer name |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `set-buffer -b '' '' ; list-buffers` |
| tmux prints | nothing |
| Exit status | 0 |
| Reason | cmd_set_buffer_exec returns CMD_RETURN_NORMAL immediately when strlen(args_string(args, 0)) == 0 before calling paste_set, skipping empty-name and UTF-8 validation. |
| Library | same as tmux. Scripts can rely on a zero-length set-buffer call succeeding without validating the name. |

### `buffers.list-r-without-O-inert`

| Quirk | list-buffers -r without -O leaves the buffer order unchanged |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-buffer -b first a`<br>`set-buffer -b second b` |
| Observe | `list-buffers -r -F '#{buffer_name}'` |
| tmux prints | `second`<br>`first` |
| Exit status | 0 |
| Reason | Without -O, sort_order_from_string(NULL) returns SORT_END, and sort_qsort exits immediately when order == SORT_END without applying sort_crit->reversed; the same sort helper makes list-keys -r without -O inert too. |
| Library | same as tmux. Scripts can rely on the existing buffer order when -r is given without a sort order. |

### `buffers.sample-clips-mid-escape`

| Quirk | buffer_sample truncates escaped text at byte 200 and can split a multi-byte escape sequence |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-buffer -b b0 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n'` |
| Observe | `list-buffers -F '#{buffer_sample}'` |
| tmux prints | `aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\...` |
| Exit status | 0 |
| Reason | paste_make_sample escapes up to 200 raw bytes with utf8_strvis and then overwrites buf + 200 with "..." when used > 200; for 199 'a' bytes followed by a newline (escaped as \\n, total 201 bytes), truncation slices between \\ and n. |
| Library | same as tmux. Scripts reading buffer samples can rely on the existing byte limit and ellipsis placement. |

### `buffers.append-without-b-new-auto`

| Quirk | set-buffer -a without -b creates a new automatic buffer instead of appending to the top buffer |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-buffer first`<br>`set-buffer -a second` |
| Observe | `list-buffers -F '#{buffer_name}=#{buffer_sample}'` |
| tmux prints | `buffer1=second`<br>`buffer0=first` |
| Exit status | 0 |
| Reason | cmd_set_buffer_exec only sets pb when -b is supplied, so without -b the args_has(args, 'a') \&\& pb != NULL branch is skipped and paste_set creates a new automatic buffer. |
| Library | same as tmux. Scripts can use set-buffer -a without a name to create an automatic buffer. |

### `buffers.only-named-three-outcomes`

| Quirk | With only named buffers present, default paste-buffer succeeds silently while show-buffer reports no buffers and delete-buffer reports no buffer |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`set-buffer -b named hello` |
| Observe | `paste-buffer ; display-message -p paste_ok ; show-buffer` |
| tmux prints | `paste_ok` |
| On standard error | `no buffers` |
| Exit status | 1 |
| Reason | paste_get_top skips non-automatic buffers and returns NULL; cmd_paste_buffer_exec treats a NULL default buffer as a silent no-op, whereas cmd_save_buffer_exec errors with plural "no buffers" and cmd_set_buffer_exec (delete-buffer / rename) errors with singular "no buffer". |
| Library | same as tmux. Scripts can rely on the distinct default paste, show and delete outcomes when only named buffers exist. |

### `keys.unbind-q-exit-zero`

| Quirk | unbind-key -q on an error exits 0 with no output yet still aborts later commands in the same ; group |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'` |
| Observe | `unbind-key -q -T missing x ; display-message -p after` |
| tmux prints | nothing |
| Exit status | 0 |
| Reason | cmd_unbind_key_exec skips cmdq_error when -q is set but still returns CMD_RETURN_ERROR; cmdq_next removes subsequent commands in the group so display-message never runs, while c->retval stays 0 because only cmdq_error sets it to 1. |
| Library | same as tmux. Scripts can rely on quiet unbind succeeding at the client level and stopping later commands in its group. |

### `keys.unbind-all-root-recreates`

| Quirk | unbind-key -aT root immediately recreates an empty root table instead of removing it |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`unbind-key -aT root` |
| Observe | `list-keys -T root` |
| tmux prints | nothing |
| Exit status | 0 |
| Reason | Every client starts with c->keytable pointing at root; when key_bindings_remove_table unlinks root, it calls server_client_set_key_table(c, NULL) on each client holding it, which calls key_bindings_get_table("root", 1) and immediately recreates an empty root table. |
| Library | same as tmux. Configuration code can clear the root table and rely on clients still having an empty root table. |

### `keys.list-notes-missing-table-exit`

| Quirk | list-keys -N without -T ends the server after unbind-key -aT prefix |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`unbind-key -aT prefix` |
| Observe | `list-keys -N` |
| tmux | the server exits |
| Reason | cmd_list_keys_get_root_and_prefix looks up "prefix" and "root" with create = 0 and passes the result directly to sort_get_key_bindings_table without a NULL check, dereferencing NULL and terminating the server when prefix is absent. |
| Library | fixed. list-keys -N without -T skips a missing prefix or root table and lists what exists instead of dereferencing null and ending the server |
| Recorded run | `new-session -d -s s0 sleep 300`<br>`unbind-key -aT prefix`<br>`list-keys -N` |
| tmux there | error `server exited unexpectedly`<br>exit status 1 |
| Library there | prints nothing |
| Record | [`differences-engine-keys.json`](../conformance/differences-engine-keys.json), [`differences-keys.json`](../conformance/differences-keys.json) |

### `keys.note-zero-falls-back`

| Quirk | A binding whose note is "0" prints its command instead of its note under list-keys -N |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`bind-key -T t0 -N 0 x display-message` |
| Observe | `list-keys -N -P '' -T t0` |
| tmux prints | ` x display-message` |
| Exit status | 0 |
| Reason | cmd_list_keys_filter_key_list retains the binding because bd->note is non-NULL, but LIST_KEYS_TEMPLATE evaluates #{?key_note,#{key_note},#{key_command}} with format_true, which treats "0" as false and prints #{key_command}. |
| Library | same as tmux. Scripts can use the default list-keys template's truth test and rely on notes equal to 0 showing the command. |

### `keys.hex-ascii-distinct-from-char`

| Quirk | A binding on 0x41 prints as A in list-keys yet fails lookup by A with unknown key |
| --- | --- |
| Setup | `new-session -d -s s0 'sleep 300'`<br>`bind-key -T t0 0x41 display-message` |
| Observe | `list-keys -T t0 0x41 ; list-keys -T t0 A` |
| tmux prints | `bind-key  -T t0 A display-message` |
| On standard error | `unknown key: A` |
| Exit status | 1 |
| Reason | key_string_lookup_string encodes hex values >= 0x20 via utf8_from_data as Unicode keys, whereas textual A encodes as raw 0x41; key_string_lookup_key renders both as A, so the table displays A while queries for A miss it. |
| Library | same as tmux. Configurations can rely on a hexadecimal key binding being distinct from a spelled-out character key. |

### `keys.ctrl-nul-strchr`

| Quirk | send-keys C-\[NUL] writes a NUL byte to the pane because C strchr matches the string terminator |
| --- | --- |
| Pane | `new-session -d -E -s s0` with a program that records what the pane is sent |
| Observe | `send-keys C-[NUL]` |
| tmux prints | nothing |
| Exit status | 0 |
| Pane receives | `\x00`, in hex `00` |
| Reason | input_key_vt10x searches standard_map\[0] with strchr(standard_map\[0], onlykey); for onlykey == 0, C strchr matches the terminating NUL at index 22 and maps it through standard_map\[1]\[22] (also 0), emitting 0x00 instead of rejecting the key. |
| Library | fixed. C-\[NUL] fails Ctrl key encoding instead of matching the C string terminator in standard_map\[0] and emitting 0x00, so send-keys falls back to literal bytes 432d5b4e554c5d instead of 00 |
| Recorded run | `new-session -d -s s0 cat -`<br>`send-keys -t s0 'C-[NUL]'` |
| tmux there | prints nothing |
| Library there | prints nothing |
| Record | [`differences-engine-keys.json`](../conformance/differences-engine-keys.json), [`differences-keys.json`](../conformance/differences-keys.json) |

### `keys.meta-ctrl-reject-partial`

| Quirk | send-keys M-C-# writes a stray ESC byte before falling back to literal M-C-# |
| --- | --- |
| Pane | `new-session -d -E -s s0` with a program that records what the pane is sent |
| Observe | `send-keys M-C-#` |
| tmux prints | nothing |
| Exit status | 0 |
| Pane receives | `\x1bM-C-#`, in hex `1b4d2d432d23` |
| Reason | input_key_vt10x writes \\033 for KEYC_META before testing whether the Ctrl base key is valid; when '#' fails and returns -1, cmd_send_keys_inject_string falls back to literal text without withdrawing the ESC, delivering \\x1bM-C-# to the pane. |
| Library | fixed. M-C-# validates the Ctrl base key before emitting ESC, so send-keys falls back to literal bytes 4d2d432d23 without writing a stray 0x1b byte |
| Recorded run | `new-session -d -s s0 cat -`<br>`send-keys -t s0 'M-C-#'` |
| tmux there | prints nothing |
| Library there | prints nothing |
| Record | [`differences-engine-keys.json`](../conformance/differences-engine-keys.json), [`differences-keys.json`](../conformance/differences-keys.json) |

### `server.move-window-r-double-link-hang`

| Quirk | move-window -r hangs the server forever when a double-linked window has both links in lastw |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`link-window -d -s $0:0 -t $0:2`<br>`select-window -t $0:2`<br>`select-window -t $0:1`<br>`move-window -r -t $0` |
| Observe | `list-sessions -F "#{session_stack}"` |
| tmux | the server stops answering |
| Reason | In session.c:786-793, session_renumber_windows rebuilds s->lastw by looking up each old entry with winlink_find_by_window(\&s->windows, wl->window), which always returns the lowest-index link of that window. When both links of @0 are in old_lastw, TAILQ_INSERT_TAIL inserts the same new winlink twice into s->lastw, forming a cycle; the next command walking s->lastw (format.c:674) loops forever at 100% CPU until SIGKILL. |
| Library | fixed. Renumbering remaps last-window history by link slot rather than by window ID, so two links to the same window stay distinct and never form a cycle in the last-window stack |
| Library prints | `1,2,0` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.move-window-r-curw-in-lastw`

| Quirk | move-window -r inserts curw into its own lastw when the current window is also linked in lastw |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`link-window -d -s $0:0 -t $0:2`<br>`select-window -t $0:2`<br>`select-window -t $0:0`<br>`move-window -r -t $0` |
| Observe | `list-sessions -F "#{active_window_index}\|#{session_stack}" ; last-window -t $0 ; list-sessions -F "#{active_window_index}\|#{session_stack}"` |
| tmux prints | `0\|0,0` |
| On standard error | `no last window` |
| Exit status | 1 |
| Reason | In session.c:786-793, session_renumber_windows maps the old index-2 winlink in old_lastw via winlink_find_by_window to the lowest-index link of @0, which is index 0 (s->curw). #{session_stack} then prints 0,0 and session_last (session.c:473-474) returns 1 because wl == s->curw, so last-window fails with no last window. |
| Library | fixed. Renumbering remaps the last-window stack by link slot rather than by window ID, so the historical link to the current window moves to index 1 instead of aliasing current index 0 |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`link-window -d -s '$0:0' -t '$0:2'`<br>`select-window -t '$0:2'`<br>`select-window -t '$0:0'`<br>`move-window -r -t '$0'`<br>`last-window -t '$0'` |
| tmux there | error `no last window`<br>exit status 1 |
| Library there | prints nothing |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.kill-window-a-double-link-destroys`

| Quirk | kill-window -a kills the targeted window too and destroys the session when it is linked twice |
| --- | --- |
| Setup | `set-option -s exit-empty off`<br>`new-session -d -s s0 -n w0 cat -`<br>`link-window -d -s $0:0 -t $0:1`<br>`kill-window -a -t $0:0` |
| Observe | `display-message -p "#{server_sessions}"` |
| tmux prints | `0` |
| Exit status | 0 |
| Reason | In cmd-kill-window.c:122-131, after killing windows other than target->wl->window, cmd_kill_window_all counts how many winlinks in the session point to wl->window; if found > 1, it calls server_kill_window(wl->window, 0) too, removing both links and destroying session \$0. |
| Library | fixed. kill-window -a removes the other links and keeps the target, so a window linked twice into one session does not take the session with it |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`link-window -d -s '$0:0' -t '$0:1'`<br>`kill-window -a -t '$0:0'`<br>`list-windows -a -F '#{session_name}:#{window_index}:#{window_id}'` |
| tmux there | error `no current target`<br>exit status 1 |
| Library there | `s0:0:@0` |
| Record | [`differences.json`](../conformance/differences.json) |

### `server.swap-pane-cross-window-resurrects-mark`

| Quirk | Cross-window swap-pane hides the marked pane without clearing it, and swapping back resurrects the mark |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`select-pane -m -t %0`<br>`swap-pane -s %1 -t %0` |
| Observe | `display-message -p "#{pane_marked_set}" ; swap-pane -s %0 -t %1 ; display-message -p "#{pane_marked_set}"` |
| tmux prints | `0`<br>`1` |
| Exit status | 0 |
| Reason | cmd-swap-pane.c:150-198 moves src_wp and dst_wp between windows without updating or clearing marked_pane. While %0 is in @1, server_check_marked (server.c:100-102) fails because the pane is no longer in the stored window @0, so #{pane_marked_set} is 0; swapping %0 back into @0 makes marked_pane valid again and #{pane_marked_set} returns to 1. |
| Library | fixed. swap-pane across windows moves the mark with the marked pane so the mark stays valid instead of hiding and resurrecting on swap-back |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t '$0:1' -n w1 cat -`<br>`select-pane -m -t %0`<br>`swap-pane -s %1 -t %0`<br>`display-message -p '#{pane_marked_set}'` |
| tmux there | `0` |
| Library there | `1` |
| Record | [`differences-engine-panes.json`](../conformance/differences-engine-panes.json) |

### `server.break-pane-occupied-index-unzooms`

| Quirk | A rejected break-pane unzooms its mixed source window |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-session -d -s other cat -`<br>`new-pane -dE -t %0`<br>`resize-pane -Z -t %0`<br>`break-pane -s %2 -t other:0` |
| Observe | `display-message -p -t %0 '#{window_zoomed_flag}:#{window_panes}'` |
| tmux prints | `0:2` |
| Exit status | 0 |
| Reason | The command unzooms the source after argument validation and index shuffling. The occupied-index error comes after the unzoom and its layout notification. |
| Library | not covered. No decision is written down yet. |

### `server.kill-pane-filter-unzooms-with-no-matches`

| Quirk | Bulk kill unzooms even when its filter rejects every pane |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-pane -dE -t %0`<br>`resize-pane -Z -t %0`<br>`kill-pane -a -f '#{window_zoomed_flag}' -t %0` |
| Observe | `display-message -p -t %0 '#{window_zoomed_flag}:#{window_panes}'` |
| tmux prints | `0:2` |
| Exit status | 0 |
| Reason | The command unzooms before walking the panes. Its filter therefore sees the restored layout and the cleared zoom flag. |
| Library | not covered. No decision is written down yet. |

### `server.rotate-window-keeps-unfitted-overlay-size`

| Quirk | Rotation copies the full-window display size of an unfitted zoom overlay |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-pane -ZAE -x 30 -y 14 -B number -t %0`<br>`rotate-window -U -t z:0` |
| Observe | `display-message -p -t %0 '#{pane_width}x#{pane_height}:#{pane_unzoomed_width}x#{pane_unzoomed_height}:#{window_zoomed_flag}'` |
| tmux prints | `80x24:28x12:0` |
| Exit status | 0 |
| Reason | A float created with -Z skips the first fit. With -A in a window that is not zoomed, window_push_zoom records no zoom to restore, so nothing fits the float afterwards. Rotation copies the existing pane coordinates and dimensions along with the cell it assigns. Without -A, 3.8a zooms the window after the creation and the next unzoom fits the float (resolved record server.rotate-window-keeps-unfitted-float-size). |
| Library | same as tmux. A pane made with -Z reports the window's size until its first fit, and scripts can read that size; rotation carries it along as tmux does and the next fit corrects it. |

### `server.tiled-new-pane-on-zoomed-float-exit`

| Quirk | new-pane -L aimed at a zoomed floating pane ends the server |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-pane -E -t %0`<br>`resize-pane -Z -t %1` |
| Observe | `new-pane -d -L -E -t %1` |
| tmux | the server exits |
| Reason | layout_get_tiled_cell refuses a floating target by its current cell. While the window is zoomed on a floating pane that pane holds the zoom cell, which is not floating, so the check passes. The function then unzooms the window, the pane has its floating cell again, and layout_split_check_space calls fatalx. Both 3.8 and 3.8a do this. In 3.8a a float made with -Z zooms its window, so the next new-pane -L reaches it. |
| Library | fixed. layout_get_tiled_cell (layout.c:1649) asks whether the target floats by the cell it holds while the window is zoomed, which is the zoom cell or none, then unzooms and splits the floating cell, where layout_split_check_space ends the server; the library asks by the pane's own cell and refuses, for the zoomed float and for a float hidden behind the zoom, and the window stays zoomed |
| Library prints | error `can't split a floating pane` |
| Record | [`differences-engine-panes.json`](../conformance/differences-engine-panes.json) |

### `server.select-pane-direction-saves-overlay-geometry`

| Quirk | A directional selection saves changes to a zoom overlay even when focus stays put |
| --- | --- |
| Setup | `new-session -d -s s -x 110 -y 32 cat -`<br>`split-window -dhE -t %0`<br>`new-pane -dE -x 42 -y 9 -X 28 -Y 1 -t %0`<br>`new-pane -dE -x 42 -y 9 -X 3 -Y 10 -t %0`<br>`new-pane -AOE -x 42 -y 9 -X 3 -Y 1 -t %0`<br>`resize-pane -Z -t %1`<br>`move-pane -L4 -t %4`<br>`select-pane -Z -L -t @0` |
| Observe | `display-message -p -t %4 '#{window_zoomed_flag}\|#{pane_left}\|#{window_layout}'` |
| tmux prints | `1\|0\|{"V":2,"L":{"t":"h","w":110,"h":32,"x":0,"y":0,"c":[{"t":"p","w":55,"h":32,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":40,"h":7,"x":0,"y":2,"a":true,"i":4,"z":0,"I":"%4"},{"t":"p","w":40,"h":7,"x":4,"y":11,"i":3,"z":1,"I":"%3"},{"t":"p","w":40,"h":7,"x":29,"y":2,"i":2,"z":2,"I":"%2"},{"t":"p","w":54,"h":32,"x":56,"y":0,"i":1,"I":"%1"}]}}` |
| Exit status | 0 |
| Reason | The direction lookup unzooms the window and restores zoom before applying any focus change. Unzoom copies the live overlay rectangle into the saved layout, so both layouts show x=0 after the lookup. |
| Library | not covered. No decision is written down yet. |

### `server.swap-pane-direction-error-unzooms`

| Quirk | A rejected directional swap unzooms a zoomed floating pane |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-pane -AE -x 42 -y 8 -X 3 -Y 1 -t %0`<br>`resize-pane -Z -t %1`<br>`swap-pane -dD -t %1` |
| Observe | `display-message -p -t %1 '#{window_zoomed_flag}:#{pane_left},#{pane_top}:#{pane_width}x#{pane_height}'` |
| tmux prints | `0:4,2:40x6` |
| Exit status | 0 |
| Reason | cmd-swap-pane.c:85-91 calls window_push_zoom before rejecting a directional swap of a floating pane. The error path calls window_pop_zoom at lines 206-209, but window_push_zoom only saves zoom for restoration when -Z was supplied. |
| Library | fixed. swap-pane -D and -U refuse floating panes before unzooming the window, so a rejected directional swap leaves zoom and pane geometry unchanged |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`new-pane -t %0 cat -`<br>`resize-pane -Z -t %1`<br>`swap-pane -D -t %1`<br>`display-message -p -t s0:0 '#{window_zoomed_flag}'` |
| tmux there | `0` |
| Library there | `1` |
| Record | [`differences-engine-panes.json`](../conformance/differences-engine-panes.json) |

### `server.swap-pane-d-same-window-asymmetry`

| Quirk | swap-pane -d within one window keeps the active pane when it is -s but changes active when it is -t |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`split-window -d -h -t $0:0 cat -` |
| Observe | `swap-pane -d -s %0 -t %1 ; list-panes -t $0:0 -F "a:#{pane_id}:#{pane_active}:#{pane_last}" ; swap-pane -d -s %1 -t %0 ; list-panes -t $0:0 -F "b:#{pane_id}:#{pane_active}:#{pane_last}"` |
| tmux prints | `a:%1:0:1`<br>`a:%0:1:0`<br>`b:%0:0:1`<br>`b:%1:1:0` |
| Exit status | 0 |
| Reason | In cmd-swap-pane.c:172-177, the -d branch uses two independent if statements (if (src_w->active == src_wp) ...; if (dst_w->active == dst_wp) ...). When src_w == dst_w and %0 is active, -s %0 -t %1 flips active to %1 and immediately flips it back to %0 (leaving %1 as pane_last), whereas -s %1 -t %0 triggers only the second if and changes active to %1. |
| Library | same as tmux. Scripts can depend on which pane remains active or becomes last after a detached swap. |

### `server.swap-window-d-selects-noncurrent`

| Quirk | swap-window -d switches the active window when swapping two non-current windows |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`new-window -d -t $0:2 -n w2 cat -`<br>`swap-window -d -s $0:1 -t $0:2` |
| Observe | `display-message -p -t $0 "#{active_window_index}\|#{session_stack}"` |
| tmux prints | `2\|2,0` |
| Exit status | 0 |
| Reason | cmd-swap-window.c:82-86 runs session_select(dst, wl_dst->idx) whenever -d is present, regardless of whether either swapped window was current. Swapping non-current windows 1 and 2 with -d therefore changes active_window_index from 0 to 2. |
| Library | same as tmux. Scripts can depend on which window is selected after a detached swap of two non-current windows. |

### `server.swap-window-breaks-target-mark`

| Quirk | swap-window breaks the mark when the target window holds the marked pane |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`select-pane -m -t $0:1.%1`<br>`swap-window -s $0:0 -t $0:1` |
| Observe | `display-message -p "#{pane_marked_set}" ; list-windows -t "~"` |
| tmux prints | `0` |
| On standard error | `no marked target` |
| Exit status | 1 |
| Reason | cmd-swap-window.c:80-81 updates marked_pane.wl only when marked_pane.wl == wl_src and ignores marked_pane.wl == wl_dst. Swapping window 0 with marked window 1 leaves marked_pane.wl pointing at index 1 (now holding @0) while marked_pane.wp (%1) is in @1 at index 0, so server_check_marked fails and \~ reports no marked target. |
| Library | fixed. swap-window updates the marked pane link whether the mark sits on the source link or the destination link, so the mark stays aligned with the moved window |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t '$0:1' -n w1 cat -`<br>`select-pane -m -t '$0:1.%1'`<br>`swap-window -s '$0:0' -t '$0:1'`<br>`list-windows -t '~' -F '#{session_id}:#{window_index}:#{window_id}'` |
| tmux there | error `no marked target`<br>exit status 1 |
| Library there | `$0:0:@1` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.list-windows-panes-line-is-total`

| Quirk | list-windows and list-panes bind #{line} to the total row count n on every row instead of the 0-based index i |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`split-window -d -h -t $0:0 cat -` |
| Observe | `list-windows -t $0 -F "W:#{window_index}:#{line}" ; list-panes -t $0:0 -F "P:#{pane_index}:#{line}"` |
| tmux prints | `W:0:2`<br>`W:1:2`<br>`P:0:2`<br>`P:1:2` |
| Exit status | 0 |
| Reason | Unlike cmd-list-sessions.c:79 which passes loop index i, both cmd-list-windows.c:97 and cmd-list-panes.c:150 call format_add(ft, "line", "%u", n), printing the total count n on every row. |
| Library | same as tmux. Scripts can rely on the total row count currently provided by the line field. |

### `server.new-window-S-b-clobbers-wl`

| Quirk | new-window -S -b -n misses an existing name and silently ignores -b because the scan clobbers wl to NULL |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`select-window -t $0:0`<br>`new-window -d -S -b -n fresh cat -` |
| Observe | `list-windows -t $0 -F "#{window_index}:#{window_name}"` |
| tmux prints | `0:w0`<br>`1:w1`<br>`2:fresh` |
| Exit status | 0 |
| Reason | In cmd-new-window.c:99, RB_FOREACH(wl, winlinks, \&s->windows) overwrites local variable wl (previously target->wl). When no window matches -n, wl exits the loop as NULL, so winlink_shuffle_up(s, wl, before) at line 131 returns -1 and new-window appends at index 2 instead of shuffling before index 0. |
| Library | same as tmux. Scripts can rely on the resulting window indexes when combining name reuse and insertion before a target. |

### `server.last-pane-empty-stack-two-panes`

| Quirk | last-pane with an empty last_panes stack switches panes in a two-pane window but fails with three or more panes |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`split-window -d -h -t $0:0 cat -`<br>`new-window -d -t $0:1 -n w1 cat -`<br>`split-window -d -h -t $0:1 cat -`<br>`split-window -d -v -t $0:1 cat -` |
| Observe | `last-pane -t $0:0 ; display-message -p -t $0:0 "#{pane_id}" ; last-pane -t $0:1` |
| tmux prints | `%1` |
| On standard error | `no last pane` |
| Exit status | 1 |
| Reason | In cmd-select-pane.c:170-179, when w->last_panes is empty (e.g. after split-window -d), tmux falls back to the adjacent pane iff window_count_panes(w, 1) == 2, so last-pane switches to %1 in a 2-pane window even though #{pane_last} is 0 on both panes, and errors no last pane in a 3-pane window. |
| Library | same as tmux. Scripts can rely on last-pane selecting the other pane in a two-pane window with no history. |

### `server.break-pane-d-single-pane-wraps-max`

| Quirk | break-pane -d on a single-pane current window at the minimum index wraps active_window_index to the maximum index |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t $0:2 -n w2 cat -`<br>`break-pane -d -s $0:0.%0 -t $0` |
| Observe | `list-sessions -F "#{active_window_index}\|#{session_stack}"` |
| tmux prints | `2\|2` |
| Exit status | 0 |
| Reason | In cmd-break-pane.c:130-141, breaking a 1-pane window links @0 at free index 1 (leaving curw at 0 because of -d) and then unlinks index 0 via session_detach (session.c:350-353). With empty lastw, session_previous(s, 0) wraps past minimum index 0 to RB_MAX (session.c:446-447), selecting index 2 rather than the relocated window at index 1. |
| Library | same as tmux. Scripts can rely on the active window wrapping to the last index after the original current slot is removed. |

### `server.canfail-options-vs-display-window`

| Quirk | For a CANFAIL target with valid session and missing window, display-message sees the current window while show-options rejects it |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -` |
| Observe | `display-message -p -t s0:99 "#{window_id}" ; show-options -w -t s0:99 window-size` |
| tmux prints | `@0` |
| On standard error | `no such window: s0:99` |
| Exit status | 1 |
| Reason | cmd_find_get_window_with_session (cmd-find.c:378-379, 499) assigns fs->w = fs->s->curw->window and clears only fs->wl = NULL on failure. Under CMD_FIND_CANFAIL, display-message formats #{window_id} from fs->w (@0), whereas options_scope_from_name (options.c:1071) checks wl == NULL and errors no such window: s0:99. |
| Library | same as tmux. Scripts can rely on display-message falling back for a missing window and show-options refusing the same target. |

### `server.canfail-ambiguous-window-writes-first`

| Quirk | set-window-option on an ambiguous window name silently succeeds and writes to the lowest-index matching window |
| --- | --- |
| Setup | `new-session -d -s s0 -n dup cat -`<br>`new-window -d -t $0:1 -n dup cat -`<br>`select-window -t $0:1`<br>`set-window-option -t s0:dup window-size smallest` |
| Observe | `show-options -w -t @0 -F "@0:#{option_value}" window-size ; show-options -w -t @1 -F "@1:#{option_value}" window-size` |
| tmux prints | `@0:smallest` |
| Exit status | 0 |
| Reason | When two winlinks match dup, cmd_find_get_window_with_session (cmd-find.c:465-472) returns -1 after storing the first match (@0) in fs->wl. Because set-window-option uses CMD_FIND_CANFAIL, cmd_find_target returns 0 with fs->wl non-NULL, so options_scope_from_name (options.c:1076) silently mutates @0 rather than rejecting the ambiguous name. |
| Library | same as tmux. The ambiguous lookup yields a deterministic successful write and leaves valid state, so it is unclear whether scripts rely on that first-match behavior. |

### `server.display-message-canfail-nulls-client`

| Quirk | From an attached client, display-message -p on a missing target clears the client instead of falling back to the client's session |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -` |
| Client | attached to `$0` |
| Observe | `display-message -p -t %999 "#{session_id}\|#{window_id}\|#{pane_id}"` |
| tmux prints | `\|\|` |
| Exit status | 0 |
| Reason | In cmd-display-message.c:122-127, when CANFAIL lookup leaves target->s == NULL, tmux sets c = NULL before calling format_defaults(ft, c, s, wl, wp), so format_defaults does not fall back to the attached client's session and all session/window/pane variables expand empty. |
| Library | same as tmux. Formats can rely on fields expanding to empty after an attached client's explicit target cannot be resolved. |

### `server.set-buffer-append-strips-automatic`

| Quirk | set-buffer -a -b buffer0 strips the automatic flag so bare delete-buffer and #{buffer_name} no longer see it |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`set-buffer one`<br>`set-buffer -a -b buffer0 two` |
| Observe | `display-message -p "#{buffer_name}" ; delete-buffer` |
| tmux prints | (empty line) |
| On standard error | `no buffer` |
| Exit status | 1 |
| Reason | In cmd-set-buffer.c:111-126 and paste.c:313, naming an existing automatic buffer with -b buffer0 re-inserts it through paste_set with automatic = 0. Subsequent paste_get_top lookups used by #{buffer_name} and bare delete-buffer inspect only automatic buffers, so #{buffer_name} expands empty and delete-buffer fails with no buffer. |
| Library | same as tmux. Scripts using named buffer updates can depend on the resulting buffer ceasing to participate in automatic-buffer lookup. |

### `server.group-current-replacement-failed-spawn`

| Quirk | A failed spawn while replacing a group's current slot can end the server |
| --- | --- |
| Setup | `new-session -d -s a -n base cat -`<br>`new-session -d -s b -t a`<br>`run-shell 'prlimit --pid #{pid} --nproc=1:1'`<br>`new-window -k -t a:0 -n replacement cat -` |
| Observe | `list-sessions -F "#{session_name}:#{window_index}"` |
| tmux | the server exits |
| Reason | spawn.c removes the current destination link before starting the replacement pane. The process limit makes the fork fail before the new link is published or peers are synchronized. |
| Library | fixed. new-window -k waits for the host to start the replacement pane before removing the replaced window, so a failed start leaves all group members and their current links unchanged |
| Recorded run | `new-session -d -s a -n base cat -`<br>`new-session -d -s b -t a`<br>`new-window -k -t a:0 -n replacement cat -` |
| tmux there | error `server exited unexpectedly`<br>exit status 1 |
| Library there | error `create window failed: fork failed: Resource temporarily unavailable` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-rekey-history-alias-hang`

| Quirk | An automatic rekey after removal can make a grouped session's history query hang |
| --- | --- |
| Setup | `new-session -d -s a -n base cat -`<br>`new-session -d -s b -t a`<br>`link-window -d -s a:0 -t a:3`<br>`new-window -dE -t a:5`<br>`new-window -dE -t a:9`<br>`select-window -t a:3`<br>`select-window -t a:5`<br>`set-option -t a renumber-windows on`<br>`kill-window -t a:9` |
| Observe | `list-sessions -F "#{session_stack}"` |
| tmux | the server stops answering |
| Reason | The enabled rekey rebuilds the history by looking up each old link by window ID. Both old links to the same window resolve to the same replacement link, and inserting it twice makes the list cyclic. |
| Library | fixed. Automatic renumbering after kill-window remaps each surviving history slot by link index rather than window ID, so double-linked windows in a group keep acyclic per-session histories |
| Library prints | `2,1,0`<br>`0` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-new-session-t-collision-desync`

| Quirk | new-session -t onto an ungrouped session whose name matches an existing group appends it without syncing its windows |
| --- | --- |
| Setup | `new-session -d -s a -t g`<br>`new-session -d -s g -n G0`<br>`new-session -d -s b -t g` |
| Observe | `list-windows -a -F "#{session_name}:#{window_index}:#{window_id}"` |
| tmux prints | `a:0:@0`<br>`b:0:@0`<br>`g:0:@1` |
| Exit status | 0 |
| Reason | In cmd-new-session.c, when -t resolves to an ungrouped session g whose name already names an existing group g, tmux adds g to group g and synchronizes only the newly created session b, leaving g with its old window @1 while a and b share @0. |
| Library | fixed. When new-session -t hits an ungrouped session whose name matches an existing group, both the colliding session and the new session synchronize from the existing group map |
| Library prints | `a:0:@0`<br>`b:0:@0`<br>`g:0:@0` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-move-window-r-desync`

| Quirk | move-window -r renumbers only the target member of a session group and leaves peers out of step |
| --- | --- |
| Setup | `new-session -d -s a -n A0`<br>`new-session -d -s b -t a`<br>`new-window -dE -t a:2 -n A2`<br>`new-window -dE -t a:5 -n A5`<br>`move-window -r -t b` |
| Observe | `list-windows -a -F "#{session_name}:#{window_index}:#{window_id}"` |
| tmux prints | `a:0:@0`<br>`a:2:@2`<br>`a:5:@3`<br>`b:0:@0`<br>`b:1:@2`<br>`b:2:@3` |
| Exit status | 0 |
| Reason | In cmd-move-window.c, -r calls session_renumber_windows on the target session alone without calling session_group_synchronize_from. |
| Library | fixed. move-window -r applies the target session's base-index renumbering to every member of its session group so peers keep matching window slots |
| Library prints | `a:0:@0`<br>`a:1:@2`<br>`a:2:@3`<br>`b:0:@0`<br>`b:1:@2`<br>`b:2:@3` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-move-window-b-same-group-desync`

| Quirk | move-window -b shifts target indexes before rejecting same-group relocation |
| --- | --- |
| Setup | `new-session -d -s a -n A0`<br>`new-session -d -s b -t a`<br>`new-window -dE -t a:2 -n A2`<br>`new-window -dE -t a:5 -n A5`<br>`move-window -b -s a:2 -t b:2` |
| Observe | `list-windows -a -F "#{session_name}:#{window_index}:#{window_id}"` |
| tmux prints | `a:0:@0`<br>`a:2:@2`<br>`a:5:@3`<br>`b:0:@0`<br>`b:3:@2`<br>`b:5:@3` |
| Exit status | 0 |
| Reason | In cmd-move-window.c, the -a/-b index shuffle runs on dst before the session_group_contains check rejects same-group relocation, leaving dst shifted relative to its peers. |
| Library | fixed. move-window and link-window reject same-group relocation before shuffling destination indexes with -a or -b, so a rejected move leaves all group members unchanged |
| Library prints | `a:0:@0`<br>`a:2:@2`<br>`a:5:@3`<br>`b:0:@0`<br>`b:2:@2`<br>`b:5:@3` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-kill-window-diff-base-index-desync`

| Quirk | kill-window with renumber-windows on renumbers each group peer with its own base-index |
| --- | --- |
| Setup | `new-session -d -s a -n A0`<br>`new-session -d -s b -t a`<br>`new-window -dE -t a:2 -n A2`<br>`new-window -dE -t a:5 -n A5`<br>`set-option -t a renumber-windows on`<br>`set-option -t b base-index 4`<br>`kill-window -t b:2` |
| Observe | `list-windows -a -F "#{session_name}:#{window_index}:#{window_id}"` |
| tmux prints | `a:0:@0`<br>`a:1:@3`<br>`b:4:@0`<br>`b:5:@3` |
| Exit status | 0 |
| Reason | In server-fn.c, automatic renumbering after window removal iterates over group peers and calls session_renumber_windows on each using that peer's own base-index option. |
| Library | fixed. Automatic renumbering after kill-window renumbers the whole session group once with the base-index of the lowest-ID member that has renumber-windows enabled |
| Library prints | `a:0:@0`<br>`a:1:@3`<br>`b:0:@0`<br>`b:1:@3` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.group-move-window-implicit-renumber-desync`

| Quirk | move-window without -s with renumber-windows on renumbers only the source member of a group |
| --- | --- |
| Setup | `new-session -d -s x -n X0`<br>`new-session -d -s a -n A0`<br>`new-session -d -s b -t a`<br>`new-window -dE -t a:2 -n A2`<br>`new-window -dE -t a:5 -n A5`<br>`set-option -t b renumber-windows on`<br>`move-window -d -t x:3` |
| Observe | `list-windows -a -F "#{session_name}:#{window_index}:#{window_id}"` |
| tmux prints | `a:2:@3`<br>`a:5:@4`<br>`b:0:@3`<br>`b:1:@4`<br>`x:0:@0`<br>`x:3:@1` |
| Exit status | 0 |
| Reason | In cmd-move-window.c, when -s is omitted and the source session has renumber-windows enabled, tmux calls session_renumber_windows on the source session alone without synchronizing its group peers. |
| Library | fixed. Implicit source renumbering after move-window without -s renumbers every member of the source session group together instead of only the source member |
| Library prints | `a:0:@3`<br>`a:1:@4`<br>`b:0:@3`<br>`b:1:@4`<br>`x:0:@0`<br>`x:3:@1` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.set-hook-R-cycle-hangs`

| Quirk | A cyclic set-hook -R hook runs without a recursion limit and hangs the server |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`set-hook -g @self "set-hook -R @self"` |
| Observe | `set-hook -R @self` |
| tmux | the server stops answering |
| Reason | Unlike automatic after-\* and event hooks, set-hook -R calls hooks_insert without suppressing further set-hook -R invocations and has no recursion depth cap. A hook whose body invokes set-hook -R on itself (or in a cycle) inserts a new copy ahead of completion forever and hangs the server. |
| Library | fixed. Direct hook execution tracks the active hook chain and returns an error when a hook invokes itself or exceeds HOOK_DEPTH_MAX instead of looping forever |
| Library prints | error `recursive hook: @self` |
| Record | [`differences-engine-hooks.json`](../conformance/differences-engine-hooks.json) |

### `server.select-window-detached-rearms-activity`

| Quirk | Selecting a window in a detached session with monitor-activity on re-arms window_activity_flag after settling |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t s0:1 -n w1 cat -`<br>`set-window-option -g monitor-activity on`<br>`select-window -t s0:1` |
| Observe | `display-message -p -t s0:1 "#{window_activity_flag}"` |
| tmux prints | `1` |
| Exit status | 0 |
| Reason | session_set_current calls winlink_clear_flags(wl) and then window_update_activity(wl->window), which queues an activity check. When alerts_check_activity runs during settle, s->attached == 0 satisfies (s->curw != wl \|\| s->attached == 0), so WINLINK_ACTIVITY is immediately set again on the newly selected current window. |
| Library | same as tmux. Scripts can observe the activity flag after selection and depend on detached sessions following different alert rules. |

### `layout.retile-narrow-neighbour`

| Quirk | Retiling a floating pane can shrink a nested tiled neighbour below its minimum span |
| --- | --- |
| Start | `new-session -d -x 3 -y 5` |
| Commands | `new-pane -E -t %0`<br>`split-window -h -t %0`<br>`split-window -v -t %0`<br>`join-pane -s %1 -t %1` |
| Observe | `display-message -p '#{window_layout}'` |
| tmux prints | `{"V":2,"L":{"t":"v","w":3,"h":5,"x":0,"y":0,"c":[{"t":"h","w":3,"h":2,"x":0,"y":0,"c":[{"t":"v","w":1,"h":2,"x":0,"y":0,"c":[{"t":"p","w":1,"h":1,"x":0,"y":0,"l":2,"i":0,"I":"%0"},{"t":"p","w":1,"h":1,"x":0,"y":2,"l":0,"i":1,"I":"%3"}]},{"t":"p","w":1,"h":2,"x":2,"y":0,"l":1,"i":2,"I":"%2"}]},{"t":"p","w":3,"h":2,"x":0,"y":3,"a":true,"i":3,"I":"%1"}]}}` |
| Reason | layout_retile_floating_pane checks only layout_split_check_space on the first tiled leaf of the neighbour, which needs span >= 3, and then shrinks the neighbour to (span - 1) / 2 without checking the neighbour's nested minimum span. Here a vertical child of height 2 holds two height-1 panes at y=0 and y=2 (required span 3), placing %3 on the border row above %1. |
| Library | fixed. Retiling a floating pane into a neighbouring subtree whose minimum span exceeds the split target fails and leaves the pane floating. |
| Library prints | `error "no space for a new pane"; layout unchanged (%0 0,0 1x2; %3 0,3 1x2; %2 2,0 1x5; %1 floating 4,2 1x1)` |
| Record | [`differences-layout.json`](../conformance/differences-layout.json) |

### `server.rotate-window-float-zorder`

| Quirk | rotate-window on a window with two floats leaves a tile before a float in list-panes -O z |
| --- | --- |
| Start | `new-session -d -x 80 -y 24` |
| Commands | `new-pane -E -t %0`<br>`new-pane -E -t %0`<br>`rotate-window -D` |
| Observe | `list-panes -O z -F '#{pane_id}:#{pane_floating_flag}:#{pane_z}'` |
| tmux prints | `%1:1:0`<br>`%2:0:1`<br>`%0:1:1` |
| Reason | rotate-window rotates pane slots while leaving a tiled pane ahead of a float in the stacking list. Because pane_z counts only earlier floats plus 1 for non-floats, the tiled pane gets rank 1 and sorts before the second float of rank 1 under -O z. |
| Library | same as tmux. Scripts can rely on the pane order and reported ranks after rotating a mix of tiled and floating panes. |

### `server.wait-for-signal-client-order`

| Quirk | wait-for -S resumes waiting clients in client-list order rather than wait arrival order |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -` |
| Clients | numbered from 0, attached to `s0`, `s0` |
| Steps | client 1 sends `wait-for ch ; set-option -ga @log 1`<br>client 0 sends `wait-for ch ; set-option -ga @log 0`<br>a `tmux` call runs `wait-for -S ch`<br>client 0 gets its answer<br>client 1 gets its answer |
| Observe | `show-options -gv @log` |
| tmux prints | `01` |
| Exit status | 0 |
| Reason | cmd_wait_for_wait appends waiters in arrival order to wc->waiters, but cmd_wait_for_signal only clears CMDQ_WAITING via cmdq_continue on every waiter. server_loop then drains queues via TAILQ_FOREACH over clients in connection order, so client 0 runs before client 1 even though wait-for -l lists client 1 first. |
| Library | same as tmux. Scripts can depend on the connection-order dispatch of clients resumed by the same signal. |

### `server.new-window-k-resurrects-mark`

| Quirk | new-window -k leaves marked_pane dangling and allocator reuse can resurrect pane_marked_set on the replacement pane |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t s0 -n w1 cat -`<br>`select-pane -m -t s0:1`<br>`kill-pane -t %0`<br>`new-window -k -n tab -t s0:1 cat -` |
| Observe | `display-message -p -t s0:1 "#{pane_marked_set}\|#{pane_marked}\|#{pane_id}"` |
| tmux prints | `1\|1\|%2` |
| Exit status | 0 |
| Reason | window_destroy (window.c:478) destroys panes through window_destroy_panes (window.c:1341-1356), which calls window_pane_destroy directly without calling window_lost_pane (window.c:1191-1192), so marked_pane.{s, wl, w, wp} is never cleared when new-window -k calls winlink_remove (spawn.c:175). When winlink_add, window_create and window_add_pane (spawn.c:188-209) immediately receive the same three freed addresses from the allocator, server_check_marked (server.c:100) and cmd_find_valid_state (cmd-find.c:684-705) match the reused pointers and report pane_marked_set=1 on the brand-new pane; runs where another allocation claims any of the three chunks report 0. |
| Library | fixed. new-window -k clears any mark on the overwritten link and its panes when replacing the window, so the mark cannot attach to the new pane |
| Library prints | `0\|0\|%2` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `server.startup-source-file-depth-kept`

| Quirk | Each source-file run while the configuration loads raises the nesting depth for good, so the 51st is refused |
| --- | --- |
| File `empty.conf` | empty |
| File `mark.conf` | `set -g @mark yes` |
| Config | `source-file {dir}/empty.conf` (50 times)<br>`source-file {dir}/mark.conf` |
| Start | `new-session -d -x 20 -y 5` |
| Observe | `display-message -p '#{?@mark,set,unset}'` |
| tmux prints | `unset` |
| Reason | cmd_source_file_exec raises the server-wide depth when the command has no client, as configuration commands do. The matching decrement happens only in cmd_source_file_complete_cb, and cmd_source_file_complete queues that callback only once cfg_finished is set; before that it discards the source-file state and returns. Every source-file run while the configuration loads therefore leaves the depth one higher, nested or not, and once 50 have run the next is refused with too many nested files even though none is still open. |
| Library | fixed. cmd_source_file_complete in cmd-source-file.c returns early when !cfg_finished and never queues cmd_source_file_complete_cb, leaking cmd_source_file_depth across independent startup files; the library always decrements depth on completion and rejects only true nesting beyond 50 active levels |
| Recorded run | `source-file /tmp/startup-0.conf`<br>...repeat 50 sequential startup source-file calls before cfg_finished...<br>`source-file /tmp/startup-50.conf` |
| tmux there | error `too many nested files`<br>exit status 1 |
| Library there | `50` |
| Record | [`differences-engine-queue.json`](../conformance/differences-engine-queue.json) |

### `server.cli-show-buffer-consumes-stdout`

| Quirk | A CLI show-buffer consumes stdout for the command list |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`set-buffer -b b yes` |
| Observe | `show-buffer -b b ; display-message -p AFTER` |
| tmux prints | `yes` |
| Output in hex | `796573` |
| Exit status | 0 |
| Reason | The buffer is written as bytes through a new file stream. Opening that stream closes the original stdout descriptor, so the later print cannot open its stdout stream. |
| Library | fixed. CLI show-buffer writes its raw bytes without closing stdout, so the following display-message in the same command list still runs and writes its output |
| Library prints | `yes`<br>`AFTER\n` |
| Record | [`differences-engine-stores.json`](../conformance/differences-engine-stores.json) |

### `server.cli-save-buffer-consumes-stdout`

| Quirk | A CLI save-buffer to - writes raw bytes and consumes stdout |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`set-buffer -b b yes` |
| Observe | `save-buffer -b b - ; display-message -p AFTER` |
| tmux prints | `yes` |
| Output in hex | `796573` |
| Exit status | 0 |
| Reason | The path - uses the same descriptor and file stream as CLI show-buffer. |
| Library | fixed. CLI save-buffer to - writes its raw bytes without closing stdout, so the following display-message in the same command list still runs and writes its output |
| Library prints | `yes`<br>`AFTER\n` |
| Record | [`differences-engine-stores.json`](../conformance/differences-engine-stores.json) |

### `server.cli-print-before-show-buffer`

| Quirk | A CLI print prevents a following show-buffer from opening stdout |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`set-buffer -b b yes` |
| Observe | `display-message -p BEFORE ; show-buffer -b b ; display-message -p AFTER` |
| tmux prints | `BEFORE`<br>`AFTER` |
| Output in hex | `4245464f52450a41465445520a` |
| On standard error | `Bad file descriptor: -` |
| Exit status | 1 |
| Reason | The ordinary print stream already owns stdout. The buffer command fails to open a fresh stream and reports the error from its completion callback. The original print stream remains usable. |
| Library | fixed. A preceding print in the same command list does not prevent CLI show-buffer from writing its raw bytes, so all three commands succeed in order |
| Library prints | `BEFORE\n`<br>`yes`<br>`AFTER\n` |
| Record | [`differences-engine-stores.json`](../conformance/differences-engine-stores.json) |

### `server.list-panes-format-overwrites-sort-array`

| Quirk | A pane loop can make list-panes revisit a pane |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`split-window -db -t a:0 cat -` |
| Observe | `list-panes -t a:0 -f '#{==:#{pane_index},0}' -F '#{P:#{pane_id};}'` |
| tmux prints | `%0;%1;`<br>`%0;%1;` |
| Exit status | 0 |
| Reason | The outer command starts with pane %1 in position zero. The P loop refills the same array in creation order, so the next outer row is also %1. |
| Library | fixed. list-panes owns its sorted pane list so a nested pane format loop never overwrites the outer iteration order |
| Library prints | `%0;%1;` |
| Record | [`differences-engine-variables.json`](../conformance/differences-engine-variables.json) |

### `server.list-windows-format-overwrites-sort-array`

| Quirk | A window loop overwrites the per-session list-windows array |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`new-window -d -t a:1 -n w1 cat -` |
| Observe | `list-windows -t a -O order -r -f '#{==:#{window_index},1}' -F 'session #{W:#{window_index};}' ; list-windows -a -O order -r -f '#{==:#{window_index},1}' -F 'all #{W:#{window_index};}'` |
| tmux prints | `session 0;1;`<br>`session 0;1;`<br>`all 0;1;` |
| Exit status | 0 |
| Reason | The per-session command and the W loop share the per-session sort array. The -a command uses the separate all-session array. |
| Library | fixed. list-windows owns its sorted winlink list so a nested window format loop never overwrites the per-session outer iteration order |
| Recorded run | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`new-window -d -t a:1 -n w1 cat -`<br>`list-windows -t a -O order -r -f '#{==:#{window_index},1}' -F 'session #{W:#{window_index};}'`<br>`list-windows -a -O order -r -f '#{==:#{window_index},1}' -F 'all #{W:#{window_index};}'` |
| tmux there | `session 0;1;`<br>`session 0;1;`<br>`all 0;1;` |
| Library there | `session 0;1;`<br>`all 0;1;` |
| Record | [`differences-engine-variables.json`](../conformance/differences-engine-variables.json) |

### `server.list-sessions-format-overwrites-sort-array`

| Quirk | A session loop can make list-sessions revisit a session |
| --- | --- |
| Setup | `new-session -d -s a -n w0 -x 80 -y 24 cat -`<br>`new-session -d -s b cat -` |
| Observe | `list-sessions -O index -r -f '#{==:#{session_name},b}' -F '#{S:#{session_name};}'` |
| tmux prints | `a;b;`<br>`a;b;` |
| Exit status | 0 |
| Reason | The S loop refills the descending outer array in ascending index order, so the next row revisits b. |
| Library | fixed. list-sessions owns its sorted session list so a nested session format loop never overwrites the outer iteration order |
| Library prints | `a;b;` |
| Record | [`differences-engine-variables.json`](../conformance/differences-engine-variables.json) |

### `server.floating-only-resize-repeats-on-cli-exit`

| Quirk | A floating-only window can emit two resize events without changing size |
| --- | --- |
| Setup | `new-session -d -s s -n floats -x 120 -y 36 cat -`<br>`set-window-option -g window-size largest`<br>`new-pane -d -t %0 -x 20 -y 5 -X 4 -Y 2 cat -`<br>`new-pane -d -t %0 -x 25 -y 8 -X 8 -Y 6 cat -`<br>`kill-pane -t %0` |
| Clients | numbered from 0, attached to `s`, `s` |
| Steps | client 0 sends `refresh-client -C 120x36`<br>client 1 sends `refresh-client -C 70x22`<br>client 0 sends `refresh-client -f !ignore-size`<br>client 1 sends `refresh-client -f !ignore-size`<br>a `tmux` call runs `set-hook -w -t s:0 window-resized 'display-message -p resized'`<br>a `tmux` call runs `set-window-option -g window-size smallest` |
| Observe | `show-hooks -w -t s:0 -F '#{window_width}x#{window_height}:#{hook_fire_count}' window-resized` |
| tmux prints | `120x36:2` |
| Exit status | 0 |
| Reason | A floating-only layout with several panes reports no room to shrink. The resize keeps the old window size and emits window-resized anyway. The CLI client's departure recalculates the size and repeats the resize. |
| Library | same as tmux. Hook consumers may depend on the existing resize notifications, and the window geometry stays valid. |

### `server.relink-after-foreign-link-resurrects-mark`

| Quirk | A mark that link-window moved onto another session's link can validate again once that link is freed and a new link of the window is made in the mark's session |
| --- | --- |
| Setup | `new-session -d -s s0 -n w0 cat -`<br>`new-session -d -s s1 -n w1 cat -`<br>`select-pane -m -t %0`<br>`link-window -d -s $0:0 -t $1:5` |
| Observe | `display-message -p -t $0:0 "#{pane_marked_set}" ; kill-session -t $1 ; link-window -d -s $0:0 -t $0:5 ; display-message -p -t $0:0 "#{pane_marked_set}\|#{pane_marked}"` |
| tmux prints | `0`<br>`1\|1` |
| Exit status | 0 |
| Reason | server_link_window rewrites marked_pane.wl to the new link in \$1 and leaves marked_pane.s at \$0 (find.link-window-breaks-mark). When \$1 goes away its links are released through winlink_remove and marked_pane.wl is left pointing at freed memory. A later winlink_add for the same window in \$0 can be given that address, and then server_check_marked and cmd_find_valid_state find marked_pane.wl among \$0's links with the marked window and report pane_marked_set=1. With kill-session and link-window in one command list the address is reused every time on the reference build; as separate commands another allocation usually takes it first and the answer stays 0. unlink-window on the link in \$1 followed by the same link-window gives the same result. |
| Library | fixed. Because link-window leaves the mark on the original surviving link, the mark stays valid before and after the foreign session is removed and never depends on freed-link address reuse |
| Recorded run | `new-session -d -s s0 -n w0 cat -`<br>`new-session -d -s s1 -n w1 cat -`<br>`select-pane -m -t %0`<br>`link-window -d -s '$0:0' -t '$1:5'`<br>`display-message -p -t '$0:0' '#{pane_marked_set}'` |
| tmux there | `0` |
| Library there | `1` |
| Record | [`differences-engine-windows.json`](../conformance/differences-engine-windows.json) |

### `layout.border-status-mixed-spread`

| Quirk | Spread can place a pane outside the window when it skips a nested split |
| --- | --- |
| Start | `new-session -d -x 20 -y 13` |
| Commands | `split-window -dh -t %0`<br>`split-window -dh -t %0`<br>`split-window -dh -t %0`<br>`select-layout f9b9,20x13,0,0[20x5,0,0[20x3,0,0,0,20x1,0,4,1],20x3,0,6,2,20x3,0,10,3]`<br>`set-window-option pane-border-status top`<br>`select-layout -E -t %0` |
| Observe | `list-panes -F '#{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `%0 0,1 20x2`<br>`%3 0,4 20x1`<br>`%2 0,6 20x6`<br>`%1 0,13 20x5` |
| Reason | The inner split is balanced after reserving a border row. At the outer split, spreading distributes the full available height among direct panes and skips the nested split. |
| Last seen in | tmux 3.8 |
| Fixed in | tmux 3.8a (`566c2de6816a`) |
| tmux now | The spread counts the nested split as a child and resizes it to its share, so the four panes tile the window under the status rows. |
| Library | same as tmux. It follows the upstream fix. |

### `layout.spread-mixed-parent`

| Quirk | Spreading a parent that mixes a pane with a nested split pushes a pane out of the window |
| --- | --- |
| Start | `new-session -d -x 12 -y 3` |
| Commands | `split-window -d -h -l 1 -t %0`<br>`split-window -d -h -l 1 -t %0`<br>`split-window -d -v -t %2`<br>`select-layout -E -t %0` |
| Observe | `list-panes -F '#{window_width}x#{window_height} #{pane_id} #{pane_left},#{pane_top} #{pane_width}x#{pane_height}'` |
| tmux prints | `12x3 %0 0,0 6x3`<br>`12x3 %2 7,0 1x1`<br>`12x3 %3 7,2 1x1`<br>`12x3 %1 9,0 5x3` |
| Reason | The spread gives the two panes the space of three children and leaves the nested split at its old width, so the last pane ends two columns past the window. |
| Last seen in | tmux 3.8 |
| Fixed in | tmux 3.8a (`566c2de6816a`) |
| tmux now | The spread counts the nested split as a child and resizes it to its share, so the panes tile the window. A nested split that cannot shrink that far is recorded as layout.spread-squeezes-nested-split. |
| Library | same as tmux. It follows the upstream fix. |

### `server.rotate-window-keeps-unfitted-float-size`

| Quirk | Rotation copies the full-window display size of an unfitted float |
| --- | --- |
| Setup | `new-session -d -x 80 -y 24 -s z cat -`<br>`new-pane -ZE -x 30 -y 14 -B number -t %0`<br>`rotate-window -U -t z:0` |
| Observe | `display-message -p -t %0 '#{pane_width}x#{pane_height}:#{pane_unzoomed_width}x#{pane_unzoomed_height}:#{window_zoomed_flag}'` |
| tmux prints | `80x24:28x12:0` |
| Exit status | 0 |
| Reason | A float created with -Z skips the first fit. Rotation copies the existing pane coordinates and dimensions along with the cell it assigns. |
| Last seen in | tmux 3.8 |
| Fixed in | tmux 3.8a (`839f682ce0b3`) |
| tmux now | The window is zoomed after a floating -Z creation, and the unzoom before the rotation fits the float to its cell. With -A in a window that is not zoomed the float still skips the fit: server.rotate-window-keeps-unfitted-overlay-size. |
| Library | same as tmux. It follows the upstream fix. |

## Harness rules

The model's server harness skips some comparisons with tmux by rule. Every rule is there because
tmux's answer depends on a freed address being used again. A rule that names no quirk is a tmux bug
the registry does not list.

| Rule | What the harness skips and why | Quirk | Library |
| --- | --- | --- | --- |
| `new-window-k-marked-reuse` | Skips `new-window -k` when its target is the marked winlink. As recorded in `server.new-window-k-resurrects-mark`, tmux may report the replacement pane as marked when it reuses the freed winlink, window and pane addresses. The model clears the mark through the overwritten link. | [`server.new-window-k-resurrects-mark`](#servernew-window-k-resurrects-mark) | fixed |
| `upstream-tmux-last-session-aba` | Omits `client_last_session` for a client whose remembered session ID has disappeared when a live session may have reused its address. Tmux can mistake that replacement for the destroyed session. The model clears the destroyed reference. | none | fixed, recorded as `server.client-last-session-dangling-pointer` below |
| `upstream-tmux-last-session-aba-switch` | Skips `switch-client -l` under the same condition for the target client. Tmux can switch that client to the replacement session through the dangling pointer. | none | fixed, recorded as `server.client-last-session-dangling-pointer` below |
| `upstream-tmux-marked-winlink-reuse` | A pane is marked and `link-window` links its window into another session. That link is then removed, including when the other session goes away, and a new link to the same window is created in the mark's own session. From then until the mark is set or cleared, omits mark validity from dumps and formats and skips `{marked}`, `~`, and commands that would use the mark as the default source. The new link can reuse the freed link's address, as recorded in `server.relink-after-foreign-link-resurrects-mark`. | [`server.relink-after-foreign-link-resurrects-mark`](#serverrelink-after-foreign-link-resurrects-mark) | fixed |

## Differences the library records on its own

These 105 records are in `conformance/` beside the fixes above, and no quirk of the model names
them. A run is the record's commands through the first answer that differs. The record of a limit
holds the command that reaches it.

### tmux behaviors the library changes

| Id | Run | tmux | Library | Why |
| --- | --- | --- | --- | --- |
| `server.client-last-session-dangling-pointer` | `new-session -d -s s0`<br>`new-session -d -s s1`<br>`switch-client -c c0 -t s1`<br>`kill-session -t s0`<br>`new-session -d -s s2`<br>`display-message -c c0 -p '#{client_last_session}'` | `s2` | (empty line) | server_destroy_session in server-fn.c:513-525 only clears c->last_session on clients attached to the destroyed session, leaving a dangling pointer on other clients that session_alive in session.c:59-68 can match against a newly allocated session reusing the freed heap address; the library clears last_session on all clients when a session closes |
| `clients.message-log-user-at-connect` | non-owner client runs a command after its OS account name changed since connect | cmdq_add_message (cmd-queue.c:546-553) calls getpwuid(uid) synchronously on every logged command for a non-owner client | prints nothing | The library does no I/O during command logging and uses the peer user name supplied in ClientPeer::Credentials at connect time (or \[unknown] when absent) |
| `server.destroy-unattached-walk-skips-session` | `new-session -d -s alpha cat -`<br>`new-session -d -s bravo cat -`<br>`new-session -d -s charlie cat -`<br>`new-session -d -s zulu cat -`<br>`set-option -t bravo destroy-unattached on ';' set-option -t charlie destroy-unattached on`<br>`list-sessions -F '#{session_name}'` | `alpha`<br>`charlie`<br>`zulu` | `alpha`<br>`zulu` | server_check_unattached in server-fn.c:539-560 destroys sessions inside RB_FOREACH over the session tree, and the step from a removed node that is not the first in name order misses the session after it, so that session is left for a later sweep; the library destroys every unattached session that has the option in the same sweep |
| `server.control-message-newline-splits-line` | ...a control client attached to a session runs the next command...<br>`display-message -l 'first\nsecond'` | `%message first`<br>`second` | `%message first\nsecond` | cmd-display-message.c:167 writes the message after %message and server_client_print in server-client.c:3227 escapes it without VIS_NL, so a newline in the message ends the line and the rest arrives as a line with no tag; the library writes the newline as a backslash and n and keeps one line per message |
| `keys.codepoint-width-key-code` | `bind-key -T review 'é' display-message -p hit`<br>`set-option -s 'codepoint-widths[0]' U+00E9=2`<br>`list-keys -T review 'é'`<br>`unbind-key -T review 'é'` | error `unknown key: é`<br>exit status 1 | `bind-key  -T review é display-message -p hit` | tmux embeds the current display width inside UTF-8 key codes (utf8.c:430,485,558-565; key-string.c:302-312), so changing codepoint-widths makes list-keys answer 'unknown key' (cmd-list-keys.c:182-189,226-230) and unbind-key miss the existing binding (cmd-unbind-key.c:82,102); the library keeps key identity independent of codepoint-widths so list-keys and unbind-key still find the binding |
| `modes.copy-incremental-empty-argument` | `new-session -d -s s0 cat -`<br>`copy-mode -t %0`<br>`send-keys -t %0 -X search-forward-incremental ''` | reads out of bounds past the terminating NUL byte of the empty argument after prefix = \*arg0++ in window_copy_cmd_search_forward_incremental (window-copy.c:3006, 3011, 3019) and window_copy_cmd_search_backward_incremental (window-copy.c:2949, 2954, 2962) | error `command search-forward-incremental: empty incremental search argument` | search-forward-incremental and search-backward-incremental require a one-byte prefix before the search pattern; tmux reads past the NUL byte on an empty argument, so the engine rejects empty arguments with a typed error |
| `modes.popup-narrow-title-underflow` | `display-popup -w 3 -h 4 -T X cat` | computes unsigned nx - 4 in screen_write_box (screen-write.c:925-929), which wraps to UINT_MAX when nx is 3 and draws the title over the right border corner | prints nothing | A 3-column bordered box has no room between its borders and corners for a title; saturating nx - 4 to 0 prevents unsigned underflow and leaves the border intact |
| `modes.popup-modify-exited-border-crash` | `display-popup -c c0 true`<br>`display-popup -c c0 -B` | popup_modify (popup.c:541-549) passes NULL pd->job to job_resize (job.c:291-295) after popup_job_complete_cb (popup.c:498) clears pd->job, dereferencing NULL and ending the server<br>error `server exited unexpectedly`<br>exit status 1 | prints nothing | Modifying the border of a popup whose program has already exited updates the frame without dereferencing a missing job or requesting a terminal resize |
| `modes.popup-modify-border-zero-size` | `display-popup -c c0 -B -w 2 -h 4 cat`<br>`display-popup -c c0 -b single` | popup_modify (popup.c:545-549) subtracts 2 from pd->sx and pd->sy without checking pd->sx > 2 \&\& pd->sy > 2, passing 0 (or unsigned wraparound) to screen_resize and job_resize | prints nothing | Adding borders to a 2-column or 2-row borderless popup updates the border style and skips ResizePopup when no positive inner dimensions exist, matching popup_resize_cb (popup.c:317) |
| `modes.popup-pane-left-underflow` | `display-popup -c c0 -x P cat` | cmd_display_menu_get_position (cmd-display-menu.c:228) formats unsigned wp->xoff - ox, which wraps past UINT_MAX when the pane starts left of the viewport offset and clamps the popup to the right edge | prints nothing | Unsigned subtraction when wp->xoff \< ox is C wraparound; clamping popup_pane_left at 0 places the popup at the left edge instead of jumping to the right edge |
| `modes.popup-mouse-bottom-underflow` | `display-popup -c c0 -y '#{popup_mouse_bottom}' cat` | cmd_display_menu_get_position (cmd-display-menu.c:202-217) computes unsigned event->m.y - h and event->m.y - h / 2 before storing into signed long n, so values below zero wrap to large unsigned numbers and clamp to the bottom | prints nothing | Signed subtraction clamps negative mouse-relative positions to 0 instead of wrapping unsigned integers and sending the popup to the bottom edge |
| `modes.popup-mouse-border-underflow` | drag mouse from inside a bordered popup onto its left or top border | popup_key_cb (popup.c:444-445) computes unsigned px = m->x - pd->px - 1 and py = m->y - pd->py - 1 when m->x == pd->px or m->y == pd->py, wrapping to UINT_MAX so 1-based mouse output reports coordinate 0 | prints nothing | Clamping inner popup mouse coordinates at 0 avoids unsigned underflow and reports 1-based coordinate 1 at the inner edge |
| `modes.popup-drag-start-outside-underflow` | Alt-left drag starting outside a popup's left or top edge and entering the popup | popup_key_cb (popup.c:425-426) computes unsigned pd->dx = m->lx - pd->px and pd->dy = m->ly - pd->py when the drag started outside the popup, wrapping dx/dy to large unsigned values so popup_handle_drag (popup.c:333-344) snaps the popup to 0 | prints nothing | Saturating the drag anchor offset at 0 avoids unsigned wraparound instead of snapping the popup to coordinate 0 |
| `modes.popup-focus-does-not-close-any-key` | `display-popup -c c0 -k true`<br>send ClientFocus event to c0 | popup_key_cb (popup.c:434-436) closes an exited -k popup on any key except mouse and paste, including KEYC_FOCUS_IN and KEYC_FOCUS_OUT which tmux delivers through the key callback | prints nothing | A terminal focus change is not a key the user pressed, so an exited -k popup stays open across focus events |
| `server.capture-pane-p-no-client` | `new-session -d -s s0 -n w0 cat -`<br>`set-hook -g after-new-window 'capture-pane -p'`<br>`new-window -t s0 cat -` | error `server exited unexpectedly`<br>exit status 1 | error `can't write to client` | cmd-capture-pane.c:443-446 dereferences cmdq_get_client(item) without checking for NULL when -p is used from a caller with no client, crashing the tmux server; the library returns "can't write to client" |
| `server.pane-input-no-client` | `new-session -d -s s0 -n w0 cat -`<br>`set-hook -g after-new-window 'split-window -I'`<br>`new-window -t s0 cat -` | error `server exited unexpectedly`<br>exit status 1 | prints nothing | window.c:2548 dereferences cmdq_get_client(item) without checking for NULL for split-window -I, new-pane -I, and display-message -I from a caller with no client, crashing the tmux server; the library continues without reading input |
| `server.rotate-window-keeps-pane-sizes` | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`split-window -d -h -t %0 cat -`<br>`set-option -w -t s0:0 pane-scrollbars on`<br>`set-option -p -t %1 pane-scrollbars-style width=4`<br>`rotate-window -D -t s0:0`<br>`list-panes -t s0:0 -F '#{pane_id}:#{pane_left},#{pane_width}'` | `%1:0,39`<br>`%0:41,35` | `%1:0,36`<br>`%0:41,38` | cmd-rotate-window.c:63-78 and 88-103 copy each pane's position and size from the pane whose place it takes and do not fit the panes again, so a pane with its own pane-scrollbars-style reports the width the other pane's scrollbar left until the next layout change; the library takes each pane's own scrollbar from the cell it now fills |
| `server.zoomed-option-skips-hidden-panes` | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`split-window -d -h -t %0 cat -`<br>`resize-pane -Z -t %0`<br>`set-option -w -t s0:0 pane-scrollbars on`<br>`list-panes -t s0:0 -F '#{pane_id}:#{pane_left},#{pane_width}'` | `%0:0,79`<br>`%1:41,39` | `%0:0,79`<br>`%1:41,38` | window_zoom (window.c:992) clears the layout cell of every pane but the zoomed one and layout_fix_panes (layout.c:429) skips a pane with no cell, so pane-scrollbars, pane-scrollbars-position, pane-scrollbars-style and pane-border-status set in a zoomed window leave the hidden panes at their old position and size until the window is unzoomed; the library applies the option to every pane at once |
| `server.split-zoom-skips-new-pane-fit` | `new-session -d -s s0 -n w0 -x 80 -y 24 cat -`<br>`set-option -w -t s0:0 pane-scrollbars on`<br>`split-window -d -h -Z -t %0 cat -`<br>`list-panes -t s0:0 -F '#{pane_id}:#{pane_left},#{pane_width}'` | `%0:0,79`<br>`%1:0,80` | `%0:0,79`<br>`%1:0,79` | spawn_pane (spawn.c:356-357) assigns the cell of a pane made with -Z through layout_fix_panes with that pane skipped, so the pane keeps the whole window's size with no scrollbar taken off until the next fit; the library keeps the same unfitted size and takes the pane's scrollbar off it |
| `server.split-window-failed-spawn-untouched` | `new-session -d -s w -n main -x 80 -y 24 cat -`<br>`split-window -d -h -E -t %0`<br>`new-pane -Z -t %0 cat -`<br>`list-panes -F '#{pane_id}:#{pane_width}x#{pane_height}:#{window_zoomed_flag}'` | With the process limit reached, new-pane fails with create pane failed: fork failed: Resource temporarily unavailable. The window is left zoomed.<br>`%0:80x24:1`<br>`%1:39x24:1` | `%0:40x24:0`<br>`%1:39x24:0` | cmd_split_window_exec (cmd-split-window.c:341) restores the zoom it pushed after the pane failed to start, so a window that was not zoomed ends zoomed with -Z, a zoomed window ends unzoomed without it, and a floating pane that was to be split keeps the smaller size; the library asks the host to start the pane before it changes the window, so a failed start leaves the zoom and every pane as they were |
| `server.run-shell-d-C-no-command` | `run-shell -d 0 -C` | error `server exited unexpectedly`<br>exit status 1 | error `argument out of range` | cmd_run_shell_exec in cmd-run-shell.c:126-133 skips the empty-argument early return when -d is set, then calls args_make_commands_prepare(self, item, 0, NULL, wait, 1) at cmd-run-shell.c:148 when -C is set; args_make_commands_prepare calls fatalx("argument out of range") at arguments.c:794 and crashes the server; the library returns an error instead of crashing |
| `server.show-buffer-no-client` | `set-buffer -b b hi`<br>`set-hook -g session-renamed 'show-buffer -b b'`<br>`new-session -d -s a cat -`<br>`rename-session -t a b` | error `server exited unexpectedly`<br>exit status 1 | prints nothing | cmd-save-buffer.c:98-99 dereferences c->session in show-buffer without checking c != NULL, stopping tmux when no client is attached; the library answers without crashing |
| `server.new-window-failed-spawn-untouched` | `new-session -d -s s0 -n w0 cat -`<br>`new-window -k -t s0:0 -n replacement cat -` | error `create window failed: fork failed: Resource temporarily unavailable`<br>exit status 1 | error `create window failed: fork failed: Resource temporarily unavailable` | new-window with -k, -a or -b starts the host pane before removing an overwritten window or shuffling existing links, so a failed start leaves all window links unchanged |
| `server.group-sync-breaks-mark` | `new-session -d -s s0 -n w0 cat -`<br>`new-session -d -t s0 -s s1`<br>`select-pane -m -t s0:0.0`<br>`new-window -d -t s1:1 -n w1 cat -`<br>`display-message -p '#{pane_marked_set}'` | `0` | `1` | session_group_synchronize_to reallocates and frees peer winlinks without updating marked_pane.wl, dropping the marked pane; the library updates peer links in place and keeps the mark valid |
| `server.session-destroy-rb-root-order` | `new-session -d -s s0 -n w0 cat -`<br>`new-window -d -t s0:1 -n w1 cat -`<br>`new-window -d -t s0:2 -n w2 cat -`<br>`kill-session -t s0` | prints nothing | prints nothing | session_destroy removes windows by repeatedly popping RB_ROOT, exposing red-black tree balancing history in window-unlinked notification order; the library unlinks windows in ascending window index order |
| `modes.tree-customize-short-screen-blank` | `new-session -d -s alpha -n w0 -x 80 -y 13 'sleep 300'`<br>`customize-mode -t alpha:0.0` | (empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line)<br>(empty line) | `(0)   + Server Options`<br>`(1)   + Session Options`<br>`(2)   + Window & Pane Options`<br>`(3)   + Session Hooks`<br>`(4)   + Window & Pane Hooks`<br>`(5)   + Global Environment`<br>`(6)   + Session Environment`<br>`(7)   + Key Table - copy-mode`<br>`(8)   + Key Table - copy-mode-vi`<br>`(9)   + Key Table - move`<br>`(M-a) + Key Table - prefix`<br>`(M-b) + Key Table - root` | mode_tree_set_height only sets mtd->height when the fixed 12-row customize preview height is strictly less than screen_size_y (mode-tree.c:637-641), leaving mtd->height at 0 on a 2 to 12 row pane so mode_tree_draw returns early and leaves the pane blank; the library clamps the list height to the pane height and draws the list |
| `modes.tree-big-preview-one-row-wraps` | `new-session -d -s alpha -n w0 -x 80 -y 2 'sleep 300'`<br>`new-session -d -s beta -n w1 -x 80 -y 2 'sleep 300'`<br>`choose-tree -t alpha:0.0 -s -NN` | `(1) + beta: 1 windows` | `(0) + alpha: 1 windows (attached)` | mode_tree_set_height clamps mtd->height up to 2 for big preview (mode-tree.c:652-653) and then checks unsigned screen_size_y(s) - mtd->height \< 2 (mode-tree.c:657), which wraps to UINT_MAX on a 1-row pane and keeps mtd->height at 2 so row 1 overwrites row 0; the library clamps the list height to screen_height and draws row 0 |
| `modes.tree-customize-format-key-note-leaks` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`bind-key -N 'my note' -T root F1 display-message one`<br>`bind-key -T root F2 display-message two`<br>`customize-mode -t alpha:0.0 -f '#{\|\|:#{==:#{key},F1},#{==:#{key},F2}}' -F '#{key}\|#{key_note}'` | `(M-b) - Key Table - root`<br>`(M-c) ├─→ + F1\|my note`<br>`(M-d) └─→ + F2\|my note` | `(M-b) - Key Table - root`<br>`(M-c) ├─→ + F1\|my note`<br>`(M-d) └─→ + F2\|` | window_customize_build_keys reuses one format_tree across every key in a table and only adds key_note when bd->note is non-NULL (window-customize.c:908-944), so a later binding without a note inherits the previous binding's key_note; the library builds fresh per-item format locals so keyless bindings see an empty key_note |
| `modes.tree-customize-format-option-value-leaks` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`customize-mode -t alpha:0.0 -f '#{\|\|:#{==:#{option_name},clear-on-attach},#{&&:#{==:#{option_name},codepoint-widths},#{==:#{option_value},on}}}'` | `(0)   - Server Options`<br>`(1)   ├─→ clear-on-attach: on`<br>`(2)   └─→ codepoint-widths` | `(0)   - Server Options`<br>`(1)   └─→ clear-on-attach: on` | window_customize_build reuses one format_tree across options and skips setting option_value when an option is an array (window-customize.c:744-757, 1085-1119), so the previous option's option_value leaks into the array parent's filter; the library evaluates each option with fresh locals and omits option_value on array parents |
| `modes.tree-customize-format-options-leak-to-env` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`set-environment -g MY_ENV val`<br>`customize-mode -t alpha:0.0 -f '#{==:#{environment_name},MY_ENV}' -F '#{environment_name}\|#{option_name}'` | `(5)   - Global Environment`<br>`(6)   └─→ MY_ENV: MY_ENV\|window-zoomed` | `(5)   - Global Environment`<br>`(6)   └─→ MY_ENV: MY_ENV\|` | window_customize_build passes the option format_tree into window_customize_build_environment without clearing option\_\* variables (window-customize.c:987-1052, 1085-1129), so the last option's variables leak into environment filters and formats; the library builds fresh locals for each environment row without option\_\* |
| `modes.tree-customize-empty-colour-sample` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`customize-mode -t alpha:0.0 -f '#{==:#{option_name},cursor-colour}'`<br>`send-keys -t alpha:0.0 Down Down Right Down` | `This is a colour option: EXAMPLE` | `This is a colour option: EXAMPLE` | for an empty colour option value or a format that expands to nothing, style_parse_colour sets sy->gc.fg to -1 instead of 8 (style.c:484-487) and style_add copies -1 onto gc->fg (style.c:453-454) so window_customize_draw_preview draws EXAMPLE with fg=-1 (options.c:1165-1175, window-customize.c:1383-1391); the text is the same on both sides and only the foreground of EXAMPLE differs: -1 in tmux, the default foreground in the library |
| `modes.tree-preview-mouse-past-end` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`set-option -g mouse on`<br>`new-window -d -t alpha -n w1 'sleep 300'`<br>`new-window -d -t alpha -n w2 'sleep 300'`<br>`new-window -d -t alpha -n w3 'sleep 300'`<br>`new-window -d -t alpha -n w4 'sleep 300'`<br>`choose-tree -w -t alpha:0.0 'set-option -g @result '"'"'%%'"'"''`<br>`send-keys -t alpha:0.0 Up '>'` | `=alpha:4.` | `=alpha:3.` | when a button-1 press in the scrolled preview strip lands in the trailing remainder past data->start + x >= data->end, window_tree_mouse clamps x to data->end - 1 and then indexes data->start + x (window-tree.c:1402-1404, 1413, 1427), which reaches past the drawn slots whenever data->start > 0 (picking a later window or pane, or falling back to Enter on the row itself); the library clamps to the last drawn slot (end - 1) |
| `modes.tree-preview-mouse-stale-slots` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`set-option -g mouse on`<br>`new-window -d -t alpha -n w1 'sleep 300'`<br>`choose-tree -w -t alpha:0.0 'set-option -g @result '"'"'%%'"'"''`<br>`send-keys -t alpha:0.0 Up i` | `=alpha:0.` | prints nothing | window_tree_draw never resets data->left, data->right, data->start, data->end or data->each when showing the info view, when the preview box has no room for slots, or when drawing a pane row (and window_tree_init zero-initializes them via xcalloc so left and right start at 0 rather than -1, window-tree.c:580-581, 677-678, 728-729, 893-914, 1115), and window_tree_mouse tests data->left and data->right before checking the current row's kind (window-tree.c:1389-1392); because the library keeps no record of what a host last drew, it does nothing and reports modes.tree-preview-mouse-stale-slots on every button-1 press below the list in choose-tree with preview enabled where tmux would read those stale fields and the library ignores the press (info view, no room for slots, and a pane row) |
| `modes.tree-preview-mouse-hidden-pane` | `new-session -d -s alpha -n w0 -x 80 -y 24 'sleep 300'`<br>`set-option -g mouse on`<br>`split-window -h -t alpha:0 'sleep 300'`<br>`split-window -h -t alpha:0 'sleep 300'`<br>`select-layout -t alpha:0 tiled`<br>`select-pane -t alpha:0.0`<br>`choose-tree -w -h -Z -t alpha:0.0 'set-option -g @result '"'"'%%'"'"''` | `=alpha:0.%1` | `=alpha:0.%2` | under choose-tree -h, window_tree_draw_window omits the chooser's own pane from the drawn slots (window-tree.c:675-676, 689-690, 744-745) and window_tree_build_window omits it from the tree (window-tree.c:367-368), but window_tree_mouse still iterates every pane of wl->window->panes without skipping data->wp (window-tree.c:1426-1430), so clicks at or after the hidden pane pick the preceding pane or fall back to the window; the library picks the pane drawn in the clicked slot |

### Limits the library has and tmux lacks

| Id | tmux | Library | Why |
| --- | --- | --- | --- |
| `limit.clients.control-subscriptions` | prints nothing | error `limit reached for control subscriptions (max 64)` | Library caps control-mode subscriptions per client at 64; tmux inserts into an unbounded RB tree in monitor.c (monitor_add), read from source |
| `limit.clients.control-subscription-bytes` | prints nothing | error `limit reached for control subscription bytes (max 4096)` | Library caps name plus format bytes of one control-mode subscription at 4,096; tmux duplicates both strings without a cap in monitor.c (monitor_parse), read from source |
| `limit.clients.control-window-sizes` | prints nothing | error `limit reached for control window sizes` | Library caps per-window size entries per control client at 1,024; tmux inserts into an unbounded RB tree in control.c (control_set_window_size), read from source |
| `limit.clients.control-pane-states` | prints nothing | error `limit reached for control pane states` | Library caps per-pane state entries per control client at 4,096; tmux inserts into an unbounded RB tree in control.c (control_add_pane), read from source |
| `limit.clients.deferred-notifications` | prints nothing | prints nothing | Library caps queued notifications deferred during one control guard block at 1,024 per client; tmux appends to an unbounded evbuffer in control.c (control_write), read from source |
| `limit.clients.message-log` | prints nothing | prints nothing | Library caps retained server message log entries at 1,024 even when message-limit is set higher; tmux allows message-limit up to INT_MAX in options-table.c and server.c (server_add_message), read from source |
| `limit.clients.acl-entries` | prints nothing | error `limit reached for server ACL entries` | Library caps server-access ACL entries at 1,024; tmux inserts into an unbounded RB tree in server-acl.c (server_acl_user_allow), read from source |
| `limit.engine.job-output` | `<5000 lines>` | `<last 4096 lines within 1048576 bytes>` | Library caps buffered output lines kept from a single run-shell job at JOB_OUTPUT_LINES_MAX (4,096 lines) and JOB_OUTPUT_BYTES_MAX (1,048,576 bytes), dropping oldest lines from the front and counting dropped lines and bytes; tmux buffers unbounded output in bufferevent in cmd-run-shell.c (cmd_run_shell_callback) |
| `limit.engine.format-job-output` | `<unbounded line>` | error `format job output too large (max 65536 bytes)` | Library caps each format job output chunk at FORMAT_JOB_OUTPUT_BYTES_MAX (65,536 bytes), each unfinished line buffer at FORMAT_JOB_LINE_BYTES_MAX (65,536 bytes), and total stored format job bytes at FORMAT_JOBS_TOTAL_BYTES_MAX (4,194,304 bytes), returning an error reply; tmux reads unbounded lines in format.c:328-390 |
| `limit.hooks.wait-channels` | prints nothing | error `too many wait channels (max 1024)` | Wait channels are bounded at WAIT_CHANNELS_MAX (1,024); adding channel 1,025 fails cleanly instead of growing without bound |
| `limit.hooks.waiters-per-channel` | prints nothing | error `too many waiters on channel (max 1024)` | Waiters and lockers on one wait channel are each bounded at WAITERS_PER_CHANNEL_MAX (1,024) |
| `limit.hooks.event-waiters` | prints nothing | error `too many event waiters (max 1024)` | Event waiters registered through wait-for -E are bounded at EVENT_WAITERS_MAX (1,024) |
| `limit.hooks.monitors` | prints nothing | error `too many hook monitors (max 1024)` | Active hook monitors are bounded at HOOK_MONITORS_MAX (1,024) |
| `limit.hooks.channel-name-bytes` | prints nothing | error `wait channel name too long (1025 bytes, max 1024)` | Wait channel names are bounded at WAIT_CHANNEL_NAME_BYTES_MAX (1,024 bytes) |
| `limit.hooks.wait-verbose-lines` | prints nothing | error `too many verbose wait lines (max 4096)` | Buffered verbose lines for one wait-for -E -v waiter are bounded at WAIT_VERBOSE_LINES_MAX (4,096) |
| `limit.hooks.parked-waits` | prints nothing | error `too many parked waits (max 1024)` | Total parked wait-for entries across all clients are bounded at PARKED_WAITS_MAX (1,024) |
| `limit.keys.pane-write-bytes` | prints nothing | error `pane write too large (max 1048576 bytes)` | Library caps the bytes written by one send-keys command at 1 MiB (1,048,576 bytes); tmux loops up to UINT_MAX times in cmd-send-keys.c with no write byte cap |
| `limit.keys.dispatch-count` | prints nothing | error `too many keys dispatched in one command (max 65536)` | Library caps keys dispatched through key tables in one send-keys command at the 65,536 queue depth limit; tmux loops up to UINT_MAX times in cmd-send-keys.c with no dispatch count cap |
| `limit.modes.prompt-history-entries` | accepts prompt-history-limit up to INT_MAX (2147483647) in options-table.c:525-532 and stores that many history entries per prompt type in prompt-history.c:186-220 | error `prompt history entries 4097 exceeds maximum 4096` | PromptHistory bounds entries per prompt type at HISTORY_ENTRIES_MAX (4096) in try_new and set_limit; the engine refuses prompt-history-limit above 4096 instead of allocating up to INT_MAX entries |
| `limit.engine.pane-modes` | keeps stacked pane modes in an unbounded TAILQ in window_pane_set_mode (window.c:1744-1781) | error `too many pane modes` | per-pane mode stacks are bounded by PANE_MODES_MAX (16) per docs/budget.md |
| `limit.modes.popup-title-bytes` | expands and duplicates popup titles without a byte cap in cmd-display-menu.c:663 and popup.c:521, and clips at draw time | error `popup title too long (max 65536 bytes)` | Popup titles are bounded by POPUP_TITLE_BYTES_MAX (65536 bytes) per docs/budget.md and return an error reply instead of growing without bound |
| `limit.panes.capture-bytes` | `<unbounded capture bytes>` | error `captured pane too large (max 16777216 bytes)` | Library caps a single host pane capture answer at CAPTURE_BYTES_MAX (16,777,216 bytes) and returns an error reply; tmux grows the capture buffer without a fixed ceiling in cmd-capture-pane.c:254-412 |
| `limit.engine.background-jobs` | prints nothing | error `too many background jobs (max 1024)` | Library caps concurrent background jobs at 1,024; tmux appends to an unbounded TAILQ in job.c (job_run), read from source |
| `limit.engine.source-files` | prints nothing | error `too many source files (max 4096)` | Library caps matched files per source-file call at 4,096; tmux grows cdata->files with xreallocarray in cmd-source-file.c (cmd_source_file_add), read from source |
| `limit.engine.cfg-causes` | exit status 1 | error `too many config errors (max 4096)` | Library caps queued config error messages at 4,096; tmux grows cfg_causes with xreallocarray in cfg.c (cfg_add_cause), read from source |
| `limit.engine.hook-queue-full` | prints nothing | prints nothing | Library drops hook commands when total queue depth reaches queue_depth, increments Engine::dropped_hooks, and records limit.engine.hook-queue-full; tmux appends to an unbounded TAILQ in cmd-queue.c (cmdq_insert_after), read from source |
| `limit.engine.silence-deadlines` | prints nothing | prints nothing | Library drops silence-alert timer re-arms when active deadlines reach DEADLINES_MAX (4,096), increments Engine::dropped_silence_timers, and records limit.engine.silence-deadlines; tmux arms per-window libevent timers without a fixed cap in alerts.c (alerts_reset_all), read from source |
| `limit.engine.key-step` | prints nothing | error `too many key step batches (max 1024)` | Library caps recorded differences (64) and queued command batches (1,024) emitted by a single key step; staged requests follow the output batch cap (65,536 ordinary plus 768 client end, 66,304 total) with drops counted in Output::dropped_requests; tmux has no fixed per-key-step cap in server-client.c (server_client_key_callback), read from source |
| `limit.engine.context-effects` | prints nothing | error `too many output lines (max 65536)` | Library caps one command context's lines (65,536), bytes over those lines (16,777,216), raw bytes (16,777,216), async errors (4,096), and staged queue/job effects (4,096) before growth; tmux appends without fixed caps in cmd-queue.c and proc.c, read from source |
| `limit.engine.output` | prints nothing | prints nothing | Library caps one step Output's replies (65,536), the lines (65,536) and bytes (16,777,216) of one reply, requests (65,536 ordinary, 256 guard end, and 768 client end, 66,560 total, counted per room), and differences (4,096), counting drops, replacing a reply past its caps with an error reply, and refusing waited requests with an error when the ordinary room is full; tmux writes replies directly to client buffers without a per-step vector limit |
| `limit.engine.lookup` | prints nothing | error `format output too long` | Library caps format lookup extra locals (256), extra formats (256), and per-value byte scratch (1,048,576) before growth; tmux allocates dynamically in format.c (format_expand_time), read from source |
| `limit.state.name-bytes` | prints nothing | error `session name too long (1025 bytes, max 1024)` | Session, window, session-group and pane-title names are bounded at NAME_BYTES_MAX (1,024 bytes); longer names fail cleanly before mutating state |
| `limit.keys.tables` | prints nothing | error `limit reached for key tables (max 256)` | Library caps key tables at 256; tmux inserts into an unbounded RB-tree in key-bindings.c (key_bindings_get_table), read from source |
| `limit.keys.bindings-per-table` | prints nothing | error `limit reached for key bindings per table (max 4096)` | Library caps bindings in one key table at 4,096; tmux inserts into an unbounded RB-tree in key-bindings.c (key_bindings_add), read from source |
| `limit.keys.table-name-bytes` | prints nothing | error `limit reached for key table name bytes (max 1024)` | Library caps key table names at 1,024 bytes; tmux duplicates table names with no length cap in key-bindings.c (key_bindings_get_table), read from source |
| `limit.keys.note-bytes` | prints nothing | error `limit reached for key binding note bytes (max 4096)` | Library caps key binding notes at 4,096 bytes; tmux duplicates notes with no length cap in key-bindings.c (key_bindings_add), read from source |
| `limit.keys.command-bytes` | prints nothing | error `limit reached for key binding command bytes (max 65536)` | Library caps one key binding command at 65,536 bytes; tmux stores the parsed command list with no byte cap in key-bindings.c (key_bindings_add, reachable via source-file bypassing the 16,384-byte client imsg cap), read from source |
| `limit.keys.total-bytes` | prints nothing | error `limit reached for key store total bytes (max 4194304)` | Library caps total table name, note and command bytes across all key tables at 4 MiB (4,194,304 bytes); tmux tracks no total byte cap across key tables in key-bindings.c (key_bindings_add), read from source |
| `limit.keys.prefix-bytes` | `<notes rows prefixed by 4097 'a' bytes>` | error `limit reached for key listing prefix bytes (max 4096)` | Library caps the list-keys -P prefix at 4,096 bytes before allocating; tmux duplicates -P with no length cap in cmd-list-keys.c (cmd_list_keys_get_prefix), read from source |
| `limit.keys.list-output-bytes` | `<16842752-byte expanded row>` | error `limit reached for key listing output bytes (max 16777216)` | Library caps the whole list-keys reply at 16 MiB (16,777,216 bytes) before allocating each row; tmux prints every expanded row with no total output cap in cmd-list-keys.c (cmd_list_keys_exec), read from source |
| `limit.keys.format-bytes` | `<65537 'a' bytes>` | error `limit reached for key format bytes (max 65536)` | Library caps list-keys -F and send-keys -N format inputs at 65,536 bytes before allocating; tmux passes any template length to format_expand in cmd-list-keys.c (cmd_list_keys_exec) and cmd-send-keys.c (cmd_send_keys_exec), read from source |
| `limit.keys.format-steps` | `<expanded line>` | error `limit reached for key format steps (max 1000000)` | Library caps one format expansion at 1,000,000 deterministic steps instead of tmux's 100 ms wall-clock FORMAT_TIME_LIMIT in format.c (format_expand_time), read from source |
| `limit.keys.send-bytes` | prints nothing | error `limit reached for send-keys bytes (max 1048576)` | Library caps send-keys input and encoded pane bytes at 1 MiB (1,048,576 bytes) before allocating; tmux iterates all arguments with no total byte cap in cmd-send-keys.c (cmd_send_keys_exec, reachable via source-file), read from source |
| `limit.layout.root-exceeds-maximum` | `10001x10 {"V":2,"L":{"t":"h","w":10001,"h":10,"x":0,"y":0,"c":[{"t":"p","w":5000,"h":10,"x":0,"y":0,"a":true,"i":0,"I":"%0"},{"t":"p","w":5000,"h":10,"x":5001,"y":0,"i":1,"I":"%1"}]}}` | `error "invalid width 10001" (or "invalid layout" for classic strings); layout unchanged (80x24 %0 0,0 40x24; %1 41,0 39x24)` | Repairing an under-reported root in a selected layout or trimming a classic string must reject any resulting window dimension above 10000. |
| `limit.options.sessions` | prints nothing | error `too many sessions (max 1024)` | Session option trees are bounded at SESSIONS_MAX (1,024); adding session 1,025 after 1,024 sessions (s0 through s1023) fails instead of growing without bound |
| `limit.options.windows` | prints nothing | error `too many windows (max 8192)` | Window option trees are bounded at WINDOWS_MAX (8,192); adding window 8,193 after 8,192 windows fails instead of growing without bound |
| `limit.options.panes` | prints nothing | error `too many panes (max 16384)` | Pane option trees are bounded at PANES_MAX (16,384); adding pane 16,385 after 16,384 panes fails instead of growing without bound |
| `limit.options.user-options` | prints nothing | error `too many user options in tree (max 1024)` | User options in one tree are bounded at USER_OPTIONS_PER_TREE_MAX (1,024); inserting @u1024 after @u0 through @u1023 fails instead of growing without bound |
| `limit.options.array-items` | prints nothing | error `too many array items (max 1024)` | Items in an option array are bounded at ARRAY_ITEMS_MAX (1,024); assigning 1,025 items fails before allocating past the bound |
| `limit.options.user-hooks` | prints nothing | error `too many user hooks (max 1024)` | Registered user hook names are bounded at REGISTERED_USER_HOOKS_MAX (1,024); registering @h1024 after @h0 through @h1023 fails instead of growing without bound |
| `limit.options.name-bytes` | prints nothing | error `option name too long (1025 bytes, max 1024)` | User option names and textual array keys are bounded at NAME_BYTES_MAX (1,024 bytes); a 1,025-byte name fails cleanly without mutating the tree |
| `limit.options.value-bytes` | prints nothing | error `option value too long (65537 bytes, max 65536)` | Option values and startup shell or editor strings are bounded at VALUE_BYTES_MAX (65,536 bytes); reaching 65,537 bytes fails cleanly without mutating the tree |
| `limit.parse.arguments` | error `command list-sessions: too many arguments (need at most 0)`<br>exit status 1 | error `too many arguments (max 1024)` | bounded parser: a command is capped at 1024 arguments (boundary: 1025 words) |
| `limit.parse.command-bytes` | (empty line) | error `command is too long` | bounded parser: expanded words in one command are capped at 65536 bytes (boundary: 65537 bytes) |
| `limit.parse.input-bytes` | (empty line) | error `input exceeds byte limit` | bounded parser: total expanded word bytes across a parse and its aliases are capped at 1048576 bytes (boundary: 1048577 bytes) |
| `limit.parse.file-bytes` | prints nothing | `-:1: file is too large` | bounded parser: source-file input is capped at 1048576 bytes (boundary: stdin is # followed by 1048575 a bytes and newline, 1048577 bytes) |
| `limit.parse.commands` | prints nothing | error `too many commands` | bounded parser: total commands produced by a parse are capped at 65536 (boundary: 65537 commands via 64 expansions of a 1024-command alias plus one command) |
| `limit.parse.env-vars` | prints nothing | error `-:4097: too many environment variables (max 4096)` | bounded parser: parse environment is capped at 4096 variables (boundary: stdin has V0=1 through V4096=1, 4097 assignments) |
| `limit.parse.block-depth` | `if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { if-shell -F 1 { list-sessions } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } } }` | error `block nesting limit exceeded` | bounded parser: nested command blocks are capped at depth 64 (boundary: 65 nested if-shell blocks) |
| `limit.parse.condition-depth` | `list-sessions` | error `conditional nesting limit exceeded` | bounded parser: nested %if blocks are capped at depth 64 (boundary: 65 nested %if/%endif pairs) |
| `limit.parse.format-depth` | (empty line) | error `format nesting limit exceeded` | bounded parser: nested #{...} formats in conditions are capped at depth 100 (boundary: 101 nested #{ blocks) |
| `limit.buffers.name-bytes` | prints nothing | error `limit reached for paste buffer name bytes (max 4096)` | Library caps paste buffer names at 4,096 cleaned bytes; tmux has no buffer name length cap in paste.c (paste_set) or tmux.c (clean_name), read from source |
| `limit.buffers.count` | prints nothing | error `limit reached for paste buffers (max 4096)` | Library caps total paste buffers at 4,096; tmux has no limit on named paste buffers in paste.c (paste_set), read from source |
| `limit.buffers.buffer-bytes` | prints nothing | error `limit reached for paste buffer bytes (max 16777216)` | Library caps one paste buffer at 16 MiB (16,777,216 bytes); tmux has no per-buffer size limit in cmd-load-buffer.c (cmd_load_buffer_done) or paste.c (paste_set), read from source |
| `limit.buffers.total-bytes` | prints nothing | error `limit reached for total paste buffer bytes (max 67108864)` | Library caps all paste buffers together at 64 MiB (67,108,864 bytes); tmux tracks no total byte cap across buffers in paste.c (paste_set), read from source |
| `limit.buffers.paste-output-bytes` | prints nothing | error `limit reached for paste output bytes (max 67108864)` | Library caps one paste-buffer reply at 64 MiB (67,108,864 bytes) before allocating or deleting for -d; tmux writes each expanded separator to wp->event with no byte limit in cmd-paste-buffer.c (cmd_paste_buffer_exec), read from source |
| `limit.env.sessions` | prints nothing | error `limit reached for environment sessions (max 1024)` | Library caps session environments at 1,024 sessions; tmux has no session count limit in session.c (session_create) or environ.c, read from source |
| `limit.env.variables` | prints nothing | error `limit reached for environment variables (max 4096)` | Library caps each environment at 4,096 variables; tmux inserts into an unbounded RB-tree in environ.c (environ_set), read from source |
| `limit.env.name-bytes` | prints nothing | error `limit reached for environment name bytes (max 4096)` | Library caps environment variable names at 4,096 bytes; tmux has no variable name length limit in cmd-set-environment.c or environ.c (environ_set), read from source |
| `limit.env.value-bytes` | prints nothing | error `limit reached for environment value bytes (max 131072)` | Library caps environment variable values at 131,072 bytes; tmux has no value byte limit in environ.c (environ_set, reachable via source-file in cmd-source-file.c bypassing the 16,384-byte CLI imsg cap in client.c), read from source |
| `limit.env.total-bytes` | prints nothing | error `limit reached for environment total bytes (max 2097152)` | Library caps total name and value bytes in one environment at 2 MiB (2,097,152 bytes); tmux tracks no total byte cap per environment in environ.c (environ_set), read from source |
