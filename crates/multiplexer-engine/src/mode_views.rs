use multiplexer_format::Flags;
use multiplexer_layout::Rect;
use multiplexer_modes::{
    prompt::{Prompt, PromptFlags, PromptMode, PromptType},
    tree::{
        Align, CustomizeItem, CustomizeScope, PreviewMode, PreviewView, SearchDirection,
        SortDirection, SortOrder, TreeFix, TreeItem, TreeLayoutMetrics, VisibleLineRef,
    },
};
use multiplexer_options::{
    Node as OptNode, OptionSpec, OptionStore, OptionType, OptionValue, PaneId as OptPaneId,
    ScalarValue, SessionId as OptSessionId, WindowId as OptWindowId, parse_array_key_ref,
};
use multiplexer_state::{
    ClientId, PaneId, SessionId, WindowId, WindowLinkSnapshot,
    environment::{SessionKey, Visibility},
};
use multiplexer_text::{
    colour::{Colour, FLAG_THEME},
    key::KeyCode,
    width::code_point as char_display_width,
};
use multiplexer_view::{
    Attributes, CellStyle, ColourMode, STATUS_WIDTH_MAX, StatusDrawBuffer, StatusDrawInput,
    StatusPosition, StatusSpanViews, StyleAlign, draw_status_line, format_width, parse_style,
    status_bar_layout,
};

use crate::{
    clients::{ClientFlags, ClientPanState, ClientTheme},
    io::{ClientKind, CopySettings, PaneFactAnswer, TerminalFeatures},
    modes::{PaneModeKind, SwitchModeState, TreeMeta, TreeModeState},
    stores::Stores,
    variables::{FormatKind, FormatTarget},
    view::{
        ClientViewError, ExpandJobClient, ExpandJobMode, ExpandJobSpec, ExpandJobTag,
        NO_JOBS_FLAGS, STATUS_EXPAND_FLAGS, ThemePalette, append_escaped_hashes,
        compute_message_area, expand_into_scratch_with_jobs, make_target, parse_expanded_style,
        parse_expanded_style_with_locals, read_array_string, read_choice, read_flag,
        read_status_lines, read_status_position, read_string, resolve_client_window,
        resolve_colour_option, resolve_status_style_with_job_mode, resolve_style_bytes,
        resolve_style_bytes_with_options, session_opt_node, status_prompt_screen_row,
        write_override_prefix,
    },
};

const COLOUR_THEME_CYAN: Colour = Colour::from_raw((FLAG_THEME | 8).cast_signed());
const TREE_HELP_DEFAULT_WIDTH: u32 = 39;
const DIFF_CUSTOMIZE_EMPTY_COLOUR_SAMPLE: &str = "modes.tree-customize-empty-colour-sample";
const CELL_ATTR_NAMES: [(Attributes, &[u8]); 15] = [
    (Attributes::BRIGHT, b"bright"),
    (Attributes::DIM, b"dim"),
    (Attributes::UNDERSCORE, b"underscore"),
    (Attributes::BLINK, b"blink"),
    (Attributes::REVERSE, b"reverse"),
    (Attributes::HIDDEN, b"hidden"),
    (Attributes::ITALICS, b"italics"),
    (Attributes::CHARSET, b"acs"),
    (Attributes::STRIKETHROUGH, b"strikethrough"),
    (Attributes::DOUBLE_UNDERSCORE, b"double-underscore"),
    (Attributes::CURLY_UNDERSCORE, b"curly-underscore"),
    (Attributes::DOTTED_UNDERSCORE, b"dotted-underscore"),
    (Attributes::DASHED_UNDERSCORE, b"dashed-underscore"),
    (Attributes::OVERLINE, b"overline"),
    (Attributes::NOATTR, b"noattr"),
];
const TREE_PREVIEW_MIN_SLOT_WIDTH: u32 = 24;
const TREE_HELP_START: [&[u8]; 20] = [
    b"#[fg=themelightgrey]      Up, k #[#{E:tree-mode-border-style},acs]x#[default] Move cursor up",
    b"#[fg=themelightgrey]    Down, j #[#{E:tree-mode-border-style},acs]x#[default] Move cursor down",
    b"#[fg=themelightgrey]          g #[#{E:tree-mode-border-style},acs]x#[default] Go to top",
    b"#[fg=themelightgrey]          G #[#{E:tree-mode-border-style},acs]x#[default] Go to bottom",
    b"#[fg=themelightgrey] PPage, C-b #[#{E:tree-mode-border-style},acs]x#[default] Page up",
    b"#[fg=themelightgrey] NPage, C-f #[#{E:tree-mode-border-style},acs]x#[default] Page down",
    b"#[fg=themelightgrey]    Left, h #[#{E:tree-mode-border-style},acs]x#[default] Collapse %1",
    b"#[fg=themelightgrey]   Right, l #[#{E:tree-mode-border-style},acs]x#[default] Expand %1",
    b"#[fg=themelightgrey]        M-- #[#{E:tree-mode-border-style},acs]x#[default] Collapse all %1s",
    b"#[fg=themelightgrey]        M-+ #[#{E:tree-mode-border-style},acs]x#[default] Expand all %1s",
    b"#[fg=themelightgrey]          t #[#{E:tree-mode-border-style},acs]x#[default] Toggle %1 tag",
    b"#[fg=themelightgrey]          T #[#{E:tree-mode-border-style},acs]x#[default] Untag all %1s",
    b"#[fg=themelightgrey]        C-t #[#{E:tree-mode-border-style},acs]x#[default] Tag all %1s",
    b"#[fg=themelightgrey]        C-s #[#{E:tree-mode-border-style},acs]x#[default] Search forward",
    b"#[fg=themelightgrey]          n #[#{E:tree-mode-border-style},acs]x#[default] Repeat search forward",
    b"#[fg=themelightgrey]          N #[#{E:tree-mode-border-style},acs]x#[default] Repeat search backward",
    b"#[fg=themelightgrey]          f #[#{E:tree-mode-border-style},acs]x#[default] Filter %1s",
    b"#[fg=themelightgrey]          O #[#{E:tree-mode-border-style},acs]x#[default] Change sort order",
    b"#[fg=themelightgrey]          r #[#{E:tree-mode-border-style},acs]x#[default] Reverse sort order",
    b"#[fg=themelightgrey]          v #[#{E:tree-mode-border-style},acs]x#[default] Toggle preview",
];
const TREE_HELP_END: [&[u8]; 1] =
    [b"#[fg=themelightgrey]  q, Escape #[#{E:tree-mode-border-style},acs]x#[default] Exit mode"];
const WINDOW_TREE_HELP_LINES: [&[u8]; 13] = [
    b"#[fg=themelightgrey]      Enter #[#{E:tree-mode-border-style},acs]x#[default] Choose selected item",
    b"#[fg=themelightgrey]       S-Up #[#{E:tree-mode-border-style},acs]x#[default] Swap current and previous window",
    b"#[fg=themelightgrey]     S-Down #[#{E:tree-mode-border-style},acs]x#[default] Swap current and next window",
    b"#[fg=themelightgrey]          x #[#{E:tree-mode-border-style},acs]x#[default] Kill selected item",
    b"#[fg=themelightgrey]          X #[#{E:tree-mode-border-style},acs]x#[default] Kill tagged items",
    b"#[fg=themelightgrey]          < #[#{E:tree-mode-border-style},acs]x#[default] Scroll previews left",
    b"#[fg=themelightgrey]          > #[#{E:tree-mode-border-style},acs]x#[default] Scroll previews right",
    b"#[fg=themelightgrey]          m #[#{E:tree-mode-border-style},acs]x#[default] Set the marked pane",
    b"#[fg=themelightgrey]          M #[#{E:tree-mode-border-style},acs]x#[default] Clear the marked pane",
    b"#[fg=themelightgrey]          i #[#{E:tree-mode-border-style},acs]x#[default] Toggle session, window and pane information",
    b"#[fg=themelightgrey]          : #[#{E:tree-mode-border-style},acs]x#[default] Run a command for each tagged item",
    b"#[fg=themelightgrey]          f #[#{E:tree-mode-border-style},acs]x#[default] Enter a format",
    b"#[fg=themelightgrey]          H #[#{E:tree-mode-border-style},acs]x#[default] Jump to the starting pane",
];
const WINDOW_BUFFER_HELP_LINES: [&[u8]; 7] = [
    b"#[fg=themelightgrey]      Enter #[#{E:tree-mode-border-style},acs]x#[default] Paste selected %1",
    b"#[fg=themelightgrey]          p #[#{E:tree-mode-border-style},acs]x#[default] Paste selected %1",
    b"#[fg=themelightgrey]          P #[#{E:tree-mode-border-style},acs]x#[default] Paste tagged %1s",
    b"#[fg=themelightgrey]          d #[#{E:tree-mode-border-style},acs]x#[default] Delete selected %1",
    b"#[fg=themelightgrey]          D #[#{E:tree-mode-border-style},acs]x#[default] Delete tagged %1s",
    b"#[fg=themelightgrey]          e #[#{E:tree-mode-border-style},acs]x#[default] Open %1 in editor",
    b"#[fg=themelightgrey]          f #[#{E:tree-mode-border-style},acs]x#[default] Enter a filter",
];
const WINDOW_CLIENT_HELP_LINES: [&[u8]; 9] = [
    b"#[fg=themelightgrey]          i #[#{E:tree-mode-border-style},acs]x#[default] Toggle info view",
    b"#[fg=themelightgrey]      Enter #[#{E:tree-mode-border-style},acs]x#[default] Choose selected %1",
    b"#[fg=themelightgrey]          d #[#{E:tree-mode-border-style},acs]x#[default] Detach selected %1",
    b"#[fg=themelightgrey]          D #[#{E:tree-mode-border-style},acs]x#[default] Detach tagged %1s",
    b"#[fg=themelightgrey]          x #[#{E:tree-mode-border-style},acs]x#[default] Detach selected %1",
    b"#[fg=themelightgrey]          X #[#{E:tree-mode-border-style},acs]x#[default] Detach tagged %1s",
    b"#[fg=themelightgrey]          z #[#{E:tree-mode-border-style},acs]x#[default] Suspend selected %1",
    b"#[fg=themelightgrey]          Z #[#{E:tree-mode-border-style},acs]x#[default] Suspend tagged %1s",
    b"#[fg=themelightgrey]          f #[#{E:tree-mode-border-style},acs]x#[default] Enter a filter",
];
const WINDOW_CUSTOMIZE_HELP_LINES: [&[u8]; 12] = [
    b"#[fg=themelightgrey]   Enter, s #[#{E:tree-mode-border-style},acs]x#[default] Set %1 value",
    b"#[fg=themelightgrey]          S #[#{E:tree-mode-border-style},acs]x#[default] Set global %1 value",
    b"#[fg=themelightgrey]          w #[#{E:tree-mode-border-style},acs]x#[default] Set window %1 value",
    b"#[fg=themelightgrey]          d #[#{E:tree-mode-border-style},acs]x#[default] Set to default value",
    b"#[fg=themelightgrey]          D #[#{E:tree-mode-border-style},acs]x#[default] Set tagged %1s to default value",
    b"#[fg=themelightgrey]          u #[#{E:tree-mode-border-style},acs]x#[default] Unset an %1",
    b"#[fg=themelightgrey]          U #[#{E:tree-mode-border-style},acs]x#[default] Unset tagged %1s",
    b"#[fg=themelightgrey]          a #[#{E:tree-mode-border-style},acs]x#[default] Change array key",
    b"#[fg=themelightgrey]          e #[#{E:tree-mode-border-style},acs]x#[default] Open %1 value in editor",
    b"#[fg=themelightgrey]          f #[#{E:tree-mode-border-style},acs]x#[default] Enter a filter",
    b"#[fg=themelightgrey]          C #[#{E:tree-mode-border-style},acs]x#[default] Toggle only changed items",
    b"#[fg=themelightgrey]          v #[#{E:tree-mode-border-style},acs]x#[default] Toggle information",
];
const TREE_PREFIX_FORMAT: &[u8] = concat!(
    "#[fg=themelightgrey]#[bg=default]#[noacs]",
    "#{p/#{mode_tree_key_width}:#{?#{!=:#{mode_tree_key},},(#{mode_tree_key}),}}",
    "#{R:#{?mode_tree_parent_last,    ,#[acs]x#[fg=themelightgrey]#[bg=default]#[noacs]   },#{mode_tree_repeat}}",
    "#{?mode_tree_branch,#[acs]#{?mode_tree_last,mq,tq}+#[fg=themelightgrey]#[bg=default]#[noacs] ,}",
    "#{?mode_tree_has_children,#{?mode_tree_expanded,#[fg=themered]-#[fg=themelightgrey]#[bg=default]#[noacs] ,#[fg=themegreen]+#[fg=themelightgrey]#[bg=default]#[noacs] },#{?mode_tree_flat,,  }}",
).as_bytes();
const TREE_PANE_INFO_LINES: [&[u8]; 8] = [
    b"#[fg=themelightgrey]Pane          #[#{E:tree-mode-border-style},acs]x#[default] #{pane_index} #[fg=themelightgrey](#{pane_id})#[default]",
    b"#[fg=themelightgrey]Title         #[#{E:tree-mode-border-style},acs]x#[default] #{pane_title}",
    b"#[fg=themelightgrey]Command       #[#{E:tree-mode-border-style},acs]x#[default] #{pane_current_command} #[fg=themelightgrey](PID #{pane_pid})#[default]",
    b"#[fg=themelightgrey]Path          #[#{E:tree-mode-border-style},acs]x#[default] #{pane_current_path}",
    b"#[fg=themelightgrey]TTY           #[#{E:tree-mode-border-style},acs]x#[default] #{pane_tty}",
    b"#[fg=themelightgrey]Position      #[#{E:tree-mode-border-style},acs]x#[default] #{pane_x},#{pane_y} #{pane_width}x#{pane_height}",
    b"#[fg=themelightgrey]Mode          #[#{E:tree-mode-border-style},acs]x#[default] #{?pane_in_mode,#{pane_mode},none}",
    b"#[fg=themelightgrey]Flags         #[#{E:tree-mode-border-style},acs]x#[default] #{?pane_active,#[fg=themegreen],#[fg=themelightgrey]}active#[default] #{?window_zoomed_flag,#[fg=themegreen],#[fg=themelightgrey]}zoomed#[default] #{?pane_marked,#[fg=themegreen],#[fg=themelightgrey]}marked#[default] #{?pane_synchronized,#[fg=themegreen],#[fg=themelightgrey]}sync#[default] #{?pane_dead,#[fg=themegreen],#[fg=themelightgrey]}dead#[default] #{?pane_pipe,#[fg=themegreen],#[fg=themelightgrey]}piped#[default]",
];
const TREE_WINDOW_INFO_LINES: [&[u8]; 6] = [
    b"#[fg=themelightgrey]Window        #[#{E:tree-mode-border-style},acs]x#[default] #{window_index}: #{window_name} #[fg=themelightgrey](#{window_id})#[default]",
    b"#[fg=themelightgrey]Size          #[#{E:tree-mode-border-style},acs]x#[default] #{window_width}x#{window_height}",
    b"#[fg=themelightgrey]Panes         #[#{E:tree-mode-border-style},acs]x#[default] #{window_panes}",
    b"#[fg=themelightgrey]Activity Time #[#{E:tree-mode-border-style},acs]x#[default] #{t:window_activity} #[fg=themelightgrey](#{t/r:window_activity})#[default]",
    b"#[fg=themelightgrey]Sessions      #[#{E:tree-mode-border-style},acs]x#[default] #{s/,/ /:window_linked_sessions_list}",
    b"#[fg=themelightgrey]Flags         #[#{E:tree-mode-border-style},acs]x#[default] #{?window_active,#[fg=themegreen],#[fg=themelightgrey]}active#[default] #{?window_last_flag,#[fg=themegreen],#[fg=themelightgrey]}last#[default] #{?window_bell_flag,#[fg=themegreen],#[fg=themelightgrey]}bell#[default] #{?window_activity_flag,#[fg=themegreen],#[fg=themelightgrey]}activity#[default] #{?window_silence_flag,#[fg=themegreen],#[fg=themelightgrey]}silence#[default] #{?window_zoomed_flag,#[fg=themegreen],#[fg=themelightgrey]}zoomed#[default] #{?window_marked_flag,#[fg=themegreen],#[fg=themelightgrey]}marked#[default]",
];
const TREE_SESSION_INFO_LINES: [&[u8]; 9] = [
    b"#[fg=themelightgrey]Session       #[#{E:tree-mode-border-style},acs]x#[default] #{session_name} #[fg=themelightgrey](#{session_id})#[default]",
    b"#[fg=themelightgrey]Created Time  #[#{E:tree-mode-border-style},acs]x#[default] #{t:session_created} #[fg=themelightgrey](#{t/r:session_created})#[default]",
    b"#[fg=themelightgrey]Activity Time #[#{E:tree-mode-border-style},acs]x#[default] #{t:session_activity} #[fg=themelightgrey](#{t/r:session_activity})#[default]",
    b"#[fg=themelightgrey]Attached Time #[#{E:tree-mode-border-style},acs]x#[default] #{?#{t:session_last_attached},#{t:session_last_attached} #[fg=themelightgrey](#{t/r:session_last_attached})#[default],never}",
    b"#[fg=themelightgrey]Clients       #[#{E:tree-mode-border-style},acs]x#[default] #{s/,/ /:session_attached_list}",
    b"#[fg=themelightgrey]Windows       #[#{E:tree-mode-border-style},acs]x#[default] #{session_windows}",
    b"#[fg=themelightgrey]Path          #[#{E:tree-mode-border-style},acs]x#[default] #{session_path}",
    b"#[fg=themelightgrey]Group         #[#{E:tree-mode-border-style},acs]x#[default] #{?session_grouped,#{session_group} (#{session_group_size}),none}",
    b"#[fg=themelightgrey]Flags         #[#{E:tree-mode-border-style},acs]x#[default] #{?session_attached,#[fg=themegreen],#[fg=themelightgrey]}attached#[default] #{?session_grouped,#[fg=themegreen],#[fg=themelightgrey]}grouped#[default] #{?session_marked,#[fg=themegreen],#[fg=themelightgrey]}marked#[default] #{?session_bell_flag,#[fg=themegreen],#[fg=themelightgrey]}bell#[default] #{?session_activity_flag,#[fg=themegreen],#[fg=themelightgrey]}activity#[default] #{?session_silence_flag,#[fg=themegreen],#[fg=themelightgrey]}silence#[default]",
];
const CLIENT_INFO_LINES: [&[u8]; 23] = [
    b"#[fg=themelightgrey]Client Name   #[#{E:tree-mode-border-style},acs]x#[default] #{client_name} #[fg=themelightgrey](PID #{client_pid})#[default]",
    b"#[fg=themelightgrey]Session       #[#{E:tree-mode-border-style},acs]x#[default] #{session_name}",
    b"#[fg=themelightgrey]Attach Time   #[#{E:tree-mode-border-style},acs]x#[default] #{t:client_created} #[fg=themelightgrey](#{t/r:client_created})#[default]",
    b"#[fg=themelightgrey]Activity Time #[#{E:tree-mode-border-style},acs]x#[default] #{t:client_activity} #[fg=themelightgrey](#{t/r:client_activity})#[default]",
    b"#[fg=themelightgrey]Terminal Type #[#{E:tree-mode-border-style},acs]x#[default] #{?client_termtype,#{client_termtype},Unknown}",
    b"#[fg=themelightgrey]TERM          #[#{E:tree-mode-border-style},acs]x#[default] #{client_termname}",
    b"#[fg=themelightgrey]Size          #[#{E:tree-mode-border-style},acs]x#[default] #{client_width}x#{client_height} #[fg=themelightgrey](cell #{client_cell_width}x#{client_cell_height})#[default]",
    b"#[fg=themelightgrey]Bytes Written #[#{E:tree-mode-border-style},acs]x#[default] #{client_written} #[fg=themelightgrey](#{client_discarded} discarded)#[default]",
    b"#[fg=themelightgrey]Features      #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:256},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:256}}#[default] #{?#{I/f:RGB},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:RGB}}#[default] #{?#{I/f:bpaste},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:bpaste}}#[default] #{?#{I/f:ccolour},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:ccolour}}#[default]",
    b"              #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:clipboard},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:clipboard}}#[default] #{?#{I/f:cstyle},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:cstyle}}#[default] #{?#{I/f:extkeys},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:extkeys}}#[default] #{?#{I/f:focus},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:focus}}#[default]",
    b"              #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:hyperlinks},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:hyperlinks}}#[default] #{?#{I/f:ignorefkeys},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:ignorefkeys}}#[default] #{?#{I/f:margins},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:margins}}#[default] #{?#{I/f:mouse},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:mouse}}#[default]",
    b"              #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:osc7},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:osc7}}#[default] #{?#{I/f:overline},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:overline}}#[default] #{?#{I/f:progressbar},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:progressbar}}#[default] #{?#{I/f:rectfill},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:rectfill}}#[default]",
    b"              #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:sixel},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:sixel}}#[default] #{?#{I/f:strikethrough},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:strikethrough}}#[default] #{?#{I/f:sync},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:sync}}#[default] #{?#{I/f:title},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:title}}#[default]",
    b"              #[#{E:tree-mode-border-style},acs]x#[default] #{?#{I/f:usstyle},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:usstyle}}#[default] #{?#{I/f:utf8},#[fg=themegreen],#[fg=themelightgrey]}#{p/15:#{l:utf8}}#[default]",
    b"#[#{E:tree-mode-border-style},acs]qqqqqqqqqqqqqqn#{R:q,#{window_width}}#[default]",
    b"#[fg=themelightgrey]prefix        #[#{E:tree-mode-border-style},acs]x#[default] #{prefix}",
    b"#[fg=themelightgrey]mouse         #[#{E:tree-mode-border-style},acs]x#[default] #{?mouse,on,#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]set-clipboard #[#{E:tree-mode-border-style},acs]x#[default] #{?#{!=:#{set-clipboard},off},#{set-clipboard},#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]get-clipboard #[#{E:tree-mode-border-style},acs]x#[default] #{?#{!=:#{get-clipboard},off},#{get-clipboard},#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]focus-events  #[#{E:tree-mode-border-style},acs]x#[default] #{?focus-events,on,#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]extended-keys #[#{E:tree-mode-border-style},acs]x#[default] #{?#{!=:#{extended-keys},off},#{extended-keys},#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]set-titles    #[#{E:tree-mode-border-style},acs]x#[default] #{?set-titles,on,#[fg=themelightgrey]off}",
    b"#[fg=themelightgrey]escape-time   #[#{E:tree-mode-border-style},acs]x#[default] #{escape-time} ms",
];

/// Read-only metadata snapshot for one session.
///
/// Returned by [`Engine::session_details`][details].
///
/// [details]: crate::Engine::session_details
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionDetails<'a> {
    pub id: SessionId,
    pub name: &'a [u8],
    pub group: Option<&'a [u8]>,
    pub window_count: u32,
    pub current_window_index: u32,
    pub last_window_index: Option<u32>,
    pub attached_count: u32,
    pub default_width: u32,
    pub default_height: u32,
    /// Session creation time, in seconds since the Unix epoch.
    pub created_sec: i64,
    /// Last session activity time, in seconds since the Unix epoch.
    pub activity_sec: i64,
}

/// Read-only metadata snapshot for one connected client.
///
/// Returned by [`Engine::client_details`][details].
///
/// [details]: crate::Engine::client_details
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientDetails<'a> {
    pub id: ClientId,
    pub name: &'a [u8],
    pub tty: &'a [u8],
    pub kind: ClientKind,
    pub session: Option<SessionId>,
    pub last_session: Option<SessionId>,
    pub width: u32,
    pub height: u32,
    /// Cell width in pixels, or `0` if unknown.
    pub cell_width: u32,
    /// Cell height in pixels, or `0` if unknown.
    pub cell_height: u32,
    pub flags: ClientFlags,
    pub features: TerminalFeatures,
    pub theme: Option<ClientTheme>,
    /// Client connection time, in seconds since the Unix epoch.
    pub created_sec: i64,
    /// Whole-second part of last client activity time (Unix epoch).
    pub activity_sec: i64,
    /// Microsecond part of last client activity time.
    pub activity_usec: i64,
    pub pan: ClientPanState,
    /// Whether the client's current window has an open menu.
    pub has_menu: bool,
    pub has_popup: bool,
    pub has_prompt: bool,
    pub has_message: bool,
}

/// Summary of a pane's interactive mode stack.
///
/// Returned by [`Engine::pane_mode_info`][info]. Inspect `top` to choose which
/// mode view builder to call instead of painting the pane's PTY grid.
///
/// [info]: crate::Engine::pane_mode_info
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneModeInfo {
    /// Topmost mode on the pane's stack, or `None` for normal terminal output.
    pub top: Option<PaneModeKind>,
    /// Number of modes on the pane's stack (at most [`PANE_MODES_MAX`]).
    ///
    /// [`PANE_MODES_MAX`]: crate::PANE_MODES_MAX
    pub depth: u32,
    /// Whether the pane has an active pane prompt or is in
    /// [`PaneModeKind::Switch`] (whose filter prompt builds through
    /// [`Engine::build_pane_prompt_view`][prompt]).
    ///
    /// [prompt]: crate::Engine::build_pane_prompt_view
    pub has_prompt: bool,
}

/// Clock display format from tmux's `clock-mode-style` window option.
///
/// Maps the four choices `12`, `24` (default), `12-with-seconds` and
/// `24-with-seconds`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ClockModeStyle {
    Hour12,
    #[default]
    Hour24,
    Hour12WithSeconds,
    Hour24WithSeconds,
}

impl ClockModeStyle {
    /// Converts a tmux `clock-mode-style` choice index (`0..=3`) to a style.
    ///
    /// Unknown choice numbers fall back to [`Self::Hour24`].
    ///
    /// ```
    /// use multiplexer_engine::ClockModeStyle;
    ///
    /// assert_eq!(ClockModeStyle::from_choice(0), ClockModeStyle::Hour12);
    /// assert_eq!(ClockModeStyle::from_choice(1), ClockModeStyle::Hour24);
    /// assert_eq!(
    ///     ClockModeStyle::from_choice(3),
    ///     ClockModeStyle::Hour24WithSeconds,
    /// );
    /// assert_eq!(ClockModeStyle::from_choice(99), ClockModeStyle::Hour24);
    /// ```
    pub const fn from_choice(choice: u32) -> Self {
        match choice {
            0 => Self::Hour12,
            2 => Self::Hour12WithSeconds,
            3 => Self::Hour24WithSeconds,
            _ => Self::Hour24,
        }
    }
}

/// Resolved settings for painting a pane in [`PaneModeKind::Clock`].
///
/// Returned by [`Engine::pane_clock_settings`][clock] and
/// [`Engine::pane_clock_settings_with_scratch`][clock_scratch].
///
/// [clock]: crate::Engine::pane_clock_settings
/// [clock_scratch]: crate::Engine::pane_clock_settings_with_scratch
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneClockSettings {
    pub colour: Colour,
    pub style: ClockModeStyle,
}

/// Copy-mode and view-mode configuration and theme-resolved styles for a pane.
///
/// Returned by [`Engine::pane_copy_view`][copy] and
/// [`Engine::pane_copy_view_with_scratch`][copy_scratch]. The `*_style` fields
/// hold the resolved values of `mode-style` and each `copy-mode-*-style`
/// window option.
///
/// [copy]: crate::Engine::pane_copy_view
/// [copy_scratch]: crate::Engine::pane_copy_view_with_scratch
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneCopySettingsView<'a> {
    /// Active copy-mode flags, source, line-number mode and key table.
    pub settings: &'a CopySettings,
    /// Pane whose terminal contents are viewed (normally the pane itself).
    pub source_pane: PaneId,
    /// Pending numeric repeat prefix typed in copy mode, or `0` when none.
    pub repeat_prefix: u32,
    /// Value of the `wrap-search` window option.
    pub wrap_search: bool,
    /// Bytes of the `word-separators` session option.
    pub word_separators: &'a [u8],
    /// Unexpanded `copy-mode-position-format` pane option template.
    pub position_format: &'a [u8],
    pub mode_style: CellStyle,
    pub selection_style: CellStyle,
    pub match_style: CellStyle,
    pub current_match_style: CellStyle,
    pub mark_style: CellStyle,
    pub position_style: CellStyle,
    pub line_number_style: CellStyle,
    pub current_line_number_style: CellStyle,
    pub current_line_style: CellStyle,
}

/// Reusable scratch storage for resolving clock and copy-mode styles.
///
/// Pass one to [`Engine::pane_clock_settings_with_scratch`][clock] or
/// [`Engine::pane_copy_view_with_scratch`][copy] to avoid heap allocations on
/// warm calls.
///
/// [clock]: crate::Engine::pane_clock_settings_with_scratch
/// [copy]: crate::Engine::pane_copy_view_with_scratch
#[derive(Clone, Debug, Default)]
pub struct StyleScratch {
    expand: Vec<u8>,
    theme: Vec<u8>,
}

impl StyleScratch {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Reusable draw buffer for an active client prompt or pane prompt.
///
/// Populate it with [`Engine::build_client_prompt_view`][client_pv] for a
/// client status-bar prompt, or [`Engine::build_pane_prompt_view`][pane_pv]
/// for a chooser inline prompt, standalone pane prompt or
/// [`PaneModeKind::Switch`] filter prompt. Passing `width == 0` (or
/// `height == 0` for pane prompts) uses the client or pane's current size.
///
/// [client_pv]: crate::Engine::build_client_prompt_view
/// [pane_pv]: crate::Engine::build_pane_prompt_view
///
/// Coordinate space depends on [`Self::owner_is_pane`]:
///
/// - Client prompt (`false`): [`Self::row`] and [`Self::area_x`] are 0-based
///   **client screen** coordinates, and [`Self::cursor_column`] is relative to
///   [`Self::area_x`] (screen column `area_x() + cursor_column()`).
/// - Pane prompt (`true`): [`Self::row`] is a 0-based **pane** row (`0` at the
///   top or `height - 1` at the bottom), [`Self::area_x`] is `0`, and
///   [`Self::cursor_column`] is the 0-based column inside the pane.
///
/// Reuse one buffer across frames: warm rebuilds allocate nothing. Any error
/// clears the buffer before returning.
///
/// # Example
///
/// ```
/// use multiplexer_engine::PromptViewBuffer;
/// # use multiplexer_engine::{
/// #     Caller, ClientKind, ClientPeer, CompletionOutcome, Engine,
/// #     EngineStartup, Input, Output, ReplyKind, RequestKind,
/// #     TerminalFeatures,
/// # };
/// # use multiplexer_state::Limits;
/// #
/// # let limits = Limits {
/// #     sessions: 4, windows: 4, links: 4, panes: 4,
/// #     panes_per_window: 4, queue_depth: 16,
/// # };
/// # let startup = EngineStartup {
/// #     time_zone: Some(b"UTC".to_vec()),
/// #     ..EngineStartup::default()
/// # };
/// # let mut engine = Engine::try_new_with_startup(limits, &startup)?;
/// # let mut out = Output::new();
/// # let mut now_ms = 1_700_000_000_000u64;
/// # engine.submit(now_ms, Input::Command {
/// #     client: None, caller: Caller::empty(),
/// #     arguments: &[b"new-session", b"-d", b"-s", b"s", b"-x", b"80",
/// #                  b"-y", b"24", b"sh"],
/// # }, &mut out);
/// # let req = out.requests().iter()
/// #     .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
/// #     .unwrap().id;
/// # out.clear();
/// # engine.submit(now_ms, Input::Completion {
/// #     request: req, outcome: CompletionOutcome::Started { pid: 100 },
/// # }, &mut out);
/// # let session = engine.state().session_by_name(b"s").unwrap();
/// # out.clear();
/// # engine.submit(now_ms, Input::ClientConnected {
/// #     name: b"/dev/pts/0", tty: b"/dev/pts/0", kind: ClientKind::Terminal,
/// #     session: Some(session), width: 80, height: 24,
/// #     features: TerminalFeatures::UTF8, peer: ClientPeer::ServerOwner,
/// # }, &mut out);
/// # let client = match out.replies()[0].kind {
/// #     ReplyKind::ClientConnected { client } => client,
/// #     _ => unreachable!(),
/// # };
/// # now_ms += 1;
/// # out.clear();
/// # engine.submit(now_ms, Input::Command {
/// #     client: Some(client), caller: Caller::empty(),
/// #     arguments: &[b"command-prompt", b"-p", b"go:"],
/// # }, &mut out);
///
/// let mut prompt = PromptViewBuffer::new();
/// let open = engine.build_client_prompt_view(client, now_ms, 0, &mut prompt)?;
///
/// assert!(open);
/// assert!(!prompt.owner_is_pane());
/// assert_eq!(prompt.label(), b"go: ");
/// assert_eq!(prompt.row(), 23);
/// assert_eq!(prompt.area_x(), 0);
/// assert_eq!(prompt.cursor_column(), 4);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct PromptViewBuffer {
    owner_is_pane: bool,
    owner_id: u32,
    row: u32,
    area_x: u32,
    area_width: u32,
    cursor: u32,
    cursor_column: u32,
    mode: PromptMode,
    prompt_type: PromptType,
    flags: PromptFlags,
    style: CellStyle,
    label: Vec<u8>,
    text: Vec<u8>,
    rendered: Vec<u8>,
    draw: StatusDrawBuffer,
    expand_scratch: Vec<u8>,
    theme_scratch: Vec<u8>,
    flags_scratch: Vec<u8>,
    input_scratch: Vec<u8>,
    composed_scratch: Vec<u8>,
}

impl Default for PromptViewBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptViewBuffer {
    pub fn new() -> Self {
        Self {
            owner_is_pane: false,
            owner_id: 0,
            row: 0,
            area_x: 0,
            area_width: 0,
            cursor: 0,
            cursor_column: 0,
            mode: PromptMode::Emacs,
            prompt_type: PromptType::Command,
            flags: PromptFlags::EMPTY,
            style: CellStyle::DEFAULT,
            label: Vec::new(),
            text: Vec::new(),
            rendered: Vec::new(),
            draw: StatusDrawBuffer::new(),
            expand_scratch: Vec::new(),
            theme_scratch: Vec::new(),
            flags_scratch: Vec::new(),
            input_scratch: Vec::new(),
            composed_scratch: Vec::new(),
        }
    }

    /// Resets the view to empty while keeping backing allocations for reuse.
    pub fn clear(&mut self) {
        self.owner_is_pane = false;
        self.owner_id = 0;
        self.row = 0;
        self.area_x = 0;
        self.area_width = 0;
        self.cursor = 0;
        self.cursor_column = 0;
        self.mode = PromptMode::Emacs;
        self.prompt_type = PromptType::Command;
        self.flags = PromptFlags::EMPTY;
        self.style = CellStyle::DEFAULT;
        self.label.clear();
        self.text.clear();
        self.rendered.clear();
        self.draw.clear();
    }

    /// Returns `true` for a pane prompt and `false` for a client prompt.
    pub const fn owner_is_pane(&self) -> bool {
        self.owner_is_pane
    }

    /// Returns the raw [`PaneId`] or [`ClientId`] number according to
    /// [`Self::owner_is_pane`].
    pub const fn owner_id(&self) -> u32 {
        self.owner_id
    }

    /// Returns the 0-based screen row (client) or pane row (pane) to paint on.
    pub const fn row(&self) -> u32 {
        self.row
    }

    /// Returns the 0-based starting column (`0` for pane prompts; aligned
    /// screen column for client prompts).
    pub const fn area_x(&self) -> u32 {
        self.area_x
    }

    /// Returns the horizontal cell width the prompt is formatted into.
    pub const fn area_width(&self) -> u32 {
        self.area_width
    }

    /// Returns the 0-based character cell index inside the input buffer.
    pub const fn cursor(&self) -> u32 {
        self.cursor
    }

    /// Returns the 0-based cursor column relative to [`Self::area_x`].
    pub const fn cursor_column(&self) -> u32 {
        self.cursor_column
    }

    pub const fn mode(&self) -> PromptMode {
        self.mode
    }

    pub const fn prompt_type(&self) -> PromptType {
        self.prompt_type
    }

    pub const fn flags(&self) -> PromptFlags {
        self.flags
    }

    pub const fn style(&self) -> CellStyle {
        self.style
    }

    /// Returns the format-expanded prompt label bytes.
    pub fn label(&self) -> &[u8] {
        &self.label
    }

    /// Returns the current raw input bytes typed into the prompt.
    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// Returns the unstyled label and scrolled input fitted to `area_width()`.
    pub fn rendered(&self) -> &[u8] {
        &self.rendered
    }

    /// Returns the styled cell buffer for the prompt row.
    pub const fn draw(&self) -> &StatusDrawBuffer {
        &self.draw
    }

    /// Iterates over the styled spans of [`Self::draw`].
    pub fn spans(&self) -> StatusSpanViews<'_> {
        self.draw.span_views()
    }
}

/// One visible match row in a [`SwitchViewBuffer`].
///
/// The selected row uses `mode-style`; fuzzy-matched columns are highlighted
/// with `switch-mode-match-style`.
#[derive(Clone, Debug)]
pub struct SwitchViewRow {
    /// 0-based index of this row in the full filtered match list.
    pub match_index: u32,
    pub session: SessionId,
    /// Window index inside `session`, or `None` for a session-only match.
    pub window_index: Option<u32>,
    pub selected: bool,
    draw: StatusDrawBuffer,
}

impl SwitchViewRow {
    fn empty() -> Self {
        Self {
            match_index: 0,
            session: SessionId::new(0),
            window_index: None,
            selected: false,
            draw: StatusDrawBuffer::new(),
        }
    }

    /// Returns the styled cell buffer for this match row.
    pub const fn draw(&self) -> &StatusDrawBuffer {
        &self.draw
    }

    /// Iterates over the styled spans of [`Self::draw`].
    pub fn spans(&self) -> StatusSpanViews<'_> {
        self.draw.span_views()
    }
}

/// Reusable draw buffer for [`PaneModeKind::Switch`].
///
/// Populate it with [`Engine::build_pane_switch_view`][switch_view]. Match
/// rows occupy the top `height - 1` rows of the pane; draw the filter prompt
/// on the bottom row using [`Engine::build_pane_prompt_view`][prompt_view].
///
/// [switch_view]: crate::Engine::build_pane_switch_view
/// [prompt_view]: crate::Engine::build_pane_prompt_view
///
/// Reuse one buffer across frames: warm rebuilds allocate nothing. Any error
/// clears the buffer before returning.
///
/// # Example
///
/// ```
/// use multiplexer_engine::SwitchViewBuffer;
/// # use multiplexer_engine::{
/// #     Caller, ClientKind, ClientPeer, CompletionOutcome, Engine,
/// #     EngineStartup, Input, KeyCode, Output, ReplyKind, RequestKind,
/// #     TerminalFeatures,
/// # };
/// # use multiplexer_state::Limits;
/// #
/// # let limits = Limits {
/// #     sessions: 4, windows: 4, links: 4, panes: 4,
/// #     panes_per_window: 4, queue_depth: 16,
/// # };
/// # let startup = EngineStartup {
/// #     time_zone: Some(b"UTC".to_vec()),
/// #     ..EngineStartup::default()
/// # };
/// # let mut engine = Engine::try_new_with_startup(limits, &startup)?;
/// # let mut out = Output::new();
/// # let mut now_ms = 1_700_000_000_000u64;
/// # engine.submit(now_ms, Input::Command {
/// #     client: None, caller: Caller::empty(),
/// #     arguments: &[b"new-session", b"-d", b"-s", b"work", b"-n", b"ed",
/// #                  b"-x", b"80", b"-y", b"24", b"sh"],
/// # }, &mut out);
/// # let req = out.requests().iter()
/// #     .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
/// #     .unwrap().id;
/// # out.clear();
/// # engine.submit(now_ms, Input::Completion {
/// #     request: req, outcome: CompletionOutcome::Started { pid: 100 },
/// # }, &mut out);
/// # let session = engine.state().session_by_name(b"work").unwrap();
/// # out.clear();
/// # engine.submit(now_ms, Input::ClientConnected {
/// #     name: b"/dev/pts/0", tty: b"/dev/pts/0", kind: ClientKind::Terminal,
/// #     session: Some(session), width: 80, height: 24,
/// #     features: TerminalFeatures::UTF8, peer: ClientPeer::ServerOwner,
/// # }, &mut out);
/// # let client = match out.replies()[0].kind {
/// #     ReplyKind::ClientConnected { client } => client,
/// #     _ => unreachable!(),
/// # };
/// # let wid = engine.state().window_link(session, 0).unwrap().window;
/// # let pane = engine.state().window(wid).unwrap().active_pane;
/// # now_ms += 1;
/// # out.clear();
/// # engine.submit(now_ms, Input::Command {
/// #     client: Some(client), caller: Caller::empty(),
/// #     arguments: &[b"switch-mode"],
/// # }, &mut out);
/// # now_ms += 1;
/// # out.clear();
/// # engine.submit(now_ms, Input::KeyInput {
/// #     client, key: KeyCode::from_raw(u64::from(b'w')),
/// # }, &mut out);
///
/// let mut view = SwitchViewBuffer::new();
/// let open = engine.build_pane_switch_view(pane, now_ms, 0, 0, &mut view)?;
///
/// assert!(open);
/// assert_eq!(view.filter(), b"w");
/// assert_eq!(view.total_matches(), 1);
/// assert_eq!(view.rows().len(), 1);
/// assert!(view.rows()[0].selected);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct SwitchViewBuffer {
    pane: PaneId,
    width: u32,
    height: u32,
    total_matches: u32,
    offset: u32,
    current: u32,
    mode_style: CellStyle,
    match_style: CellStyle,
    filter: Vec<u8>,
    rows: Vec<SwitchViewRow>,
    row_count: usize,
    expand_scratch: Vec<u8>,
    theme_scratch: Vec<u8>,
}

impl Default for SwitchViewBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SwitchViewBuffer {
    pub fn new() -> Self {
        Self {
            pane: PaneId::new(0),
            width: 0,
            height: 0,
            total_matches: 0,
            offset: 0,
            current: 0,
            mode_style: CellStyle::DEFAULT,
            match_style: CellStyle::DEFAULT,
            filter: Vec::new(),
            rows: Vec::new(),
            row_count: 0,
            expand_scratch: Vec::new(),
            theme_scratch: Vec::new(),
        }
    }

    /// Resets the view to empty while keeping backing allocations for reuse.
    pub fn clear(&mut self) {
        self.pane = PaneId::new(0);
        self.width = 0;
        self.height = 0;
        self.total_matches = 0;
        self.offset = 0;
        self.current = 0;
        self.mode_style = CellStyle::DEFAULT;
        self.match_style = CellStyle::DEFAULT;
        self.filter.clear();
        self.row_count = 0;
    }

    pub const fn pane(&self) -> PaneId {
        self.pane
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    pub const fn total_matches(&self) -> u32 {
        self.total_matches
    }

    /// Returns the 0-based match index of the first visible row in
    /// [`Self::rows`].
    pub const fn offset(&self) -> u32 {
        self.offset
    }

    /// Returns the 0-based match index of the currently selected entry.
    pub const fn current(&self) -> u32 {
        self.current
    }

    pub const fn mode_style(&self) -> CellStyle {
        self.mode_style
    }

    pub const fn match_style(&self) -> CellStyle {
        self.match_style
    }

    pub fn filter(&self) -> &[u8] {
        &self.filter
    }

    /// Returns the visible match rows in top-to-bottom order (at most
    /// `height() - 1`).
    pub fn rows(&self) -> &[SwitchViewRow] {
        &self.rows[..self.row_count]
    }
}

/// Kind of content filling the preview area of a [`TreeViewBuffer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreePreviewKind {
    /// Preview is hidden, empty or has zero inner size.
    #[default]
    None,
    /// Live pane or client rectangles in [`TreeViewBuffer::preview_slots`].
    ///
    /// For `choose-client`, [`TreeViewBuffer::preview_lines`] also holds the
    /// previewed client's status-bar rows.
    PaneSlots,
    /// Styled text lines in [`TreeViewBuffer::preview_lines`] (info views,
    /// paste-buffer contents or `customize-mode` descriptions).
    Lines,
}

/// One pane or client preview box inside [`TreeViewBuffer::preview_slots`].
///
/// Paint the slot border using `border_style`, paint [`Self::label_draw`] when
/// [`Self::has_label`] is `true`, and paint the referenced `pane`'s terminal
/// contents inside unless `hide_content` is `true` or `pane` is `None`.
#[derive(Clone, Debug)]
pub struct TreePreviewSlot {
    /// Box rectangle in 0-based pane coordinates inside `preview_inner()`.
    pub rect: Rect,
    pub pane: Option<PaneId>,
    pub window: Option<WindowId>,
    pub window_index: Option<u32>,
    pub session: Option<SessionId>,
    pub client: Option<ClientId>,
    pub active: bool,
    /// Whether `-h` hides the chooser's own pane contents from this slot.
    pub hide_content: bool,
    pub border_style: CellStyle,
    pub label_style: CellStyle,
    has_label: bool,
    label_draw: StatusDrawBuffer,
}

impl TreePreviewSlot {
    fn empty() -> Self {
        Self {
            rect: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            pane: None,
            window: None,
            window_index: None,
            session: None,
            client: None,
            active: false,
            hide_content: false,
            border_style: CellStyle::DEFAULT,
            label_style: CellStyle::DEFAULT,
            has_label: false,
            label_draw: StatusDrawBuffer::new(),
        }
    }

    /// Returns `true` when `tree-mode-preview-format` produced a non-empty
    /// label and `rect` is at least 5 by 3 cells.
    pub const fn has_label(&self) -> bool {
        self.has_label
    }

    /// Returns the styled slot label (at most `rect.width - 4` cells).
    pub const fn label_draw(&self) -> &StatusDrawBuffer {
        &self.label_draw
    }

    /// Iterates over the styled spans of [`Self::label_draw`].
    pub fn label_spans(&self) -> StatusSpanViews<'_> {
        self.label_draw.span_views()
    }
}

/// One visible list row in a [`TreeViewBuffer`].
#[derive(Clone, Debug)]
pub struct TreeViewRow {
    /// 0-based index among all currently visible (expanded, filtered) lines.
    pub line_index: u32,
    /// Nesting depth in the tree, starting at `0` for top-level items.
    pub depth: u32,
    pub selected: bool,
    pub tagged: bool,
    pub expanded: bool,
    pub has_children: bool,
    draw: StatusDrawBuffer,
}

impl TreeViewRow {
    fn empty() -> Self {
        Self {
            line_index: 0,
            depth: 0,
            selected: false,
            tagged: false,
            expanded: false,
            has_children: false,
            draw: StatusDrawBuffer::new(),
        }
    }

    /// Returns the styled cell buffer for the whole row (shortcut key, tree
    /// prefix, aligned name, tag marker and item text).
    pub const fn draw(&self) -> &StatusDrawBuffer {
        &self.draw
    }

    /// Iterates over the styled spans of [`Self::draw`].
    pub fn spans(&self) -> StatusSpanViews<'_> {
        self.draw.span_views()
    }
}

/// Centered modal box shown while waiting for an external editor in a chooser.
///
/// Appears in [`TreeViewBuffer::waiting_box`] for `choose-buffer` and
/// `customize-mode` after pressing `e`. Draw the border at `rect` and paint
/// [`TreeViewBuffer::waiting_text`] at `(text_x, text_y)` using `style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeWaitingBox {
    /// 3-row outer box rectangle in 0-based pane coordinates.
    pub rect: Rect,
    /// 0-based pane column where [`TreeViewBuffer::waiting_text`] starts.
    pub text_x: u32,
    /// 0-based pane row where [`TreeViewBuffer::waiting_text`] is drawn.
    pub text_y: u32,
    pub style: CellStyle,
}

/// Reusable draw buffer for tree-based choosers.
///
/// Covers [`PaneModeKind::Tree`] (`choose-tree` and `find-window`),
/// [`PaneModeKind::Buffer`] (`choose-buffer`), [`PaneModeKind::Client`]
/// (`choose-client`) and [`PaneModeKind::Customize`] (`customize-mode`).
/// Populate it with [`Engine::build_pane_tree_view_with_output`][with_out] (or
/// [`Engine::build_pane_tree_view_with_output_and_facts`][with_out_facts] for
/// on-demand pane facts), or the read-only
/// [`Engine::build_pane_tree_view`][readonly] /
/// [`Engine::build_pane_tree_view_with_facts`][readonly_facts].
///
/// [with_out]: crate::Engine::build_pane_tree_view_with_output
/// [with_out_facts]: crate::Engine::build_pane_tree_view_with_output_and_facts
/// [readonly]: crate::Engine::build_pane_tree_view
/// [readonly_facts]: crate::Engine::build_pane_tree_view_with_facts
///
/// All rectangles are in 0-based **pane** coordinates inside `width()` by
/// `height()`. Paint a chooser in five steps:
///
/// 1. List rows: paint [`Self::rows`] on the top `list_height()` rows.
/// 2. Preview: when [`Self::preview_visible`] is `true`, paint the border at
///    [`Self::preview_box`] with `border_style()` and `preview_title()`, draw
///    scroll indicators when [`Self::preview_scroll_left`] or
///    [`Self::preview_scroll_right`] is `true`, and fill
///    [`Self::preview_inner`] according to [`Self::preview_kind`].
/// 3. Inline prompt: when [`Self::has_prompt`] is `true`, paint the pane
///    prompt from [`Engine::build_pane_prompt_view`][prompt_view] on row `0`
///    if [`Self::prompt_top`] is `true` or the bottom row otherwise.
/// 4. Help overlay: when [`Self::help_visible`] is `true` and
///    [`Self::help_lines`] is non-empty, paint [`Self::help_box`] and its
///    lines.
/// 5. Editor box: when [`Self::waiting_box`] is `Some`, paint that centered
///    box and [`Self::waiting_text`].
///
/// [prompt_view]: crate::Engine::build_pane_prompt_view
///
/// Reuse one buffer across frames: warm rebuilds allocate nothing. Any error
/// clears the buffer before returning.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{
///     PaneModeKind, TreePreviewKind, TreeViewBuffer,
/// };
/// # use multiplexer_engine::{
/// #     Caller, ClientKind, ClientPeer, CompletionOutcome, Engine,
/// #     EngineStartup, Input, Output, ReplyKind, RequestKind,
/// #     TerminalFeatures,
/// # };
/// # use multiplexer_state::Limits;
/// #
/// # let limits = Limits {
/// #     sessions: 4, windows: 4, links: 4, panes: 4,
/// #     panes_per_window: 4, queue_depth: 16,
/// # };
/// # let startup = EngineStartup {
/// #     time_zone: Some(b"UTC".to_vec()),
/// #     ..EngineStartup::default()
/// # };
/// # let mut engine = Engine::try_new_with_startup(limits, &startup)?;
/// # let mut out = Output::new();
/// # let mut now_ms = 1_700_000_000_000u64;
/// # engine.submit(now_ms, Input::Command {
/// #     client: None, caller: Caller::empty(),
/// #     arguments: &[b"new-session", b"-d", b"-s", b"work", b"-n", b"ed",
/// #                  b"-x", b"80", b"-y", b"24", b"sh"],
/// # }, &mut out);
/// # let req = out.requests().iter()
/// #     .find(|r| matches!(r.kind, RequestKind::StartPane { .. }))
/// #     .unwrap().id;
/// # out.clear();
/// # engine.submit(now_ms, Input::Completion {
/// #     request: req, outcome: CompletionOutcome::Started { pid: 100 },
/// # }, &mut out);
/// # let session = engine.state().session_by_name(b"work").unwrap();
/// # out.clear();
/// # engine.submit(now_ms, Input::ClientConnected {
/// #     name: b"/dev/pts/0", tty: b"/dev/pts/0", kind: ClientKind::Terminal,
/// #     session: Some(session), width: 80, height: 24,
/// #     features: TerminalFeatures::UTF8, peer: ClientPeer::ServerOwner,
/// # }, &mut out);
/// # let client = match out.replies()[0].kind {
/// #     ReplyKind::ClientConnected { client } => client,
/// #     _ => unreachable!(),
/// # };
/// # let wid = engine.state().window_link(session, 0).unwrap().window;
/// # let pane = engine.state().window(wid).unwrap().active_pane;
/// # now_ms += 1;
/// # out.clear();
/// # engine.submit(now_ms, Input::Command {
/// #     client: Some(client), caller: Caller::empty(),
/// #     arguments: &[b"choose-tree"],
/// # }, &mut out);
///
/// let mut view = TreeViewBuffer::new();
/// let open = engine.build_pane_tree_view(pane, now_ms, 0, 0, &mut view)?;
///
/// assert!(open);
/// assert_eq!(view.mode(), PaneModeKind::Tree);
/// assert_eq!(view.rows().len(), 3);
/// assert_eq!(view.preview_kind(), TreePreviewKind::PaneSlots);
/// assert_eq!(view.preview_slots().len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct TreeViewBuffer {
    pane: PaneId,
    mode: PaneModeKind,
    width: u32,
    height: u32,
    list_height: u32,
    total_lines: u32,
    offset: u32,
    current: Option<u32>,
    tagged_count: u32,
    sort_order: Option<SortOrder>,
    sort_reversed: bool,
    preview_mode: PreviewMode,
    preview_view: PreviewView,
    preview_visible: bool,
    preview_box: Rect,
    preview_inner: Rect,
    preview_scroll_left: bool,
    preview_scroll_right: bool,
    preview_kind: TreePreviewKind,
    preview_client_status_at_top: bool,
    hide_preview_this_pane: bool,
    filter_active: bool,
    filter_no_matches: bool,
    filter: Vec<u8>,
    search_active: bool,
    search_backward: bool,
    search_icase: bool,
    search: Vec<u8>,
    has_prompt: bool,
    prompt_top: bool,
    help_visible: bool,
    help_box: Rect,
    waiting_box: Option<TreeWaitingBox>,
    waiting_text: Vec<u8>,
    fix: Option<TreeFix>,
    customize_fixes: Vec<&'static str>,
    selection_style: CellStyle,
    border_style: CellStyle,
    rows: Vec<TreeViewRow>,
    row_count: usize,
    preview_title: Vec<u8>,
    preview_slots: Vec<TreePreviewSlot>,
    preview_slot_count: usize,
    preview_lines: Vec<StatusDrawBuffer>,
    preview_line_count: usize,
    help_lines: Vec<StatusDrawBuffer>,
    help_line_count: usize,
    expand_scratch: Vec<u8>,
    theme_scratch: Vec<u8>,
    row_prefix_scratch: Vec<u8>,
    row_text_scratch: Vec<u8>,
    tmp_draw_scratch: StatusDrawBuffer,
    links_scratch: Vec<WindowLinkSnapshot>,
    panes_scratch: Vec<PaneId>,
    line_scratch: Vec<u8>,
    value_scratch: Vec<u8>,
    customize_scratch: Vec<u8>,
}

impl Default for TreeViewBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TreeViewBuffer {
    pub fn new() -> Self {
        Self {
            pane: PaneId::new(0),
            mode: PaneModeKind::Tree,
            width: 0,
            height: 0,
            list_height: 0,
            total_lines: 0,
            offset: 0,
            current: None,
            tagged_count: 0,
            sort_order: None,
            sort_reversed: false,
            preview_mode: PreviewMode::Off,
            preview_view: PreviewView::Preview,
            preview_visible: false,
            preview_box: empty_rect(),
            preview_inner: empty_rect(),
            preview_scroll_left: false,
            preview_scroll_right: false,
            preview_kind: TreePreviewKind::None,
            preview_client_status_at_top: false,
            hide_preview_this_pane: false,
            filter_active: false,
            filter_no_matches: false,
            filter: Vec::new(),
            search_active: false,
            search_backward: false,
            search_icase: false,
            search: Vec::new(),
            has_prompt: false,
            prompt_top: false,
            help_visible: false,
            help_box: empty_rect(),
            waiting_box: None,
            waiting_text: Vec::new(),
            fix: None,
            customize_fixes: Vec::new(),
            selection_style: CellStyle::DEFAULT,
            border_style: CellStyle::DEFAULT,
            rows: Vec::new(),
            row_count: 0,
            preview_title: Vec::new(),
            preview_slots: Vec::new(),
            preview_slot_count: 0,
            preview_lines: Vec::new(),
            preview_line_count: 0,
            help_lines: Vec::new(),
            help_line_count: 0,
            expand_scratch: Vec::new(),
            theme_scratch: Vec::new(),
            row_prefix_scratch: Vec::new(),
            row_text_scratch: Vec::new(),
            tmp_draw_scratch: StatusDrawBuffer::new(),
            links_scratch: Vec::new(),
            panes_scratch: Vec::new(),
            line_scratch: Vec::new(),
            value_scratch: Vec::new(),
            customize_scratch: Vec::new(),
        }
    }

    /// Resets the view to empty while keeping backing allocations for reuse.
    pub fn clear(&mut self) {
        self.pane = PaneId::new(0);
        self.mode = PaneModeKind::Tree;
        self.width = 0;
        self.height = 0;
        self.list_height = 0;
        self.total_lines = 0;
        self.offset = 0;
        self.current = None;
        self.tagged_count = 0;
        self.sort_order = None;
        self.sort_reversed = false;
        self.preview_mode = PreviewMode::Off;
        self.preview_view = PreviewView::Preview;
        self.preview_visible = false;
        self.preview_box = empty_rect();
        self.preview_inner = empty_rect();
        self.preview_scroll_left = false;
        self.preview_scroll_right = false;
        self.preview_kind = TreePreviewKind::None;
        self.preview_client_status_at_top = false;
        self.hide_preview_this_pane = false;
        self.filter_active = false;
        self.filter_no_matches = false;
        self.filter.clear();
        self.search_active = false;
        self.search_backward = false;
        self.search_icase = false;
        self.search.clear();
        self.has_prompt = false;
        self.prompt_top = false;
        self.help_visible = false;
        self.help_box = empty_rect();
        self.waiting_box = None;
        self.waiting_text.clear();
        self.fix = None;
        self.customize_fixes.clear();
        self.selection_style = CellStyle::DEFAULT;
        self.border_style = CellStyle::DEFAULT;
        self.row_count = 0;
        self.preview_title.clear();
        self.preview_slot_count = 0;
        self.preview_line_count = 0;
        self.help_line_count = 0;
    }

    pub const fn pane(&self) -> PaneId {
        self.pane
    }

    pub const fn mode(&self) -> PaneModeKind {
        self.mode
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns the number of top pane rows allocated to the item list.
    pub const fn list_height(&self) -> u32 {
        self.list_height
    }

    pub const fn total_lines(&self) -> u32 {
        self.total_lines
    }

    /// Returns the 0-based visible line index of the first row in
    /// [`Self::rows`].
    pub const fn offset(&self) -> u32 {
        self.offset
    }

    /// Returns the 0-based visible line index of the cursor, or `None` when
    /// the list is empty.
    pub const fn current(&self) -> Option<u32> {
        self.current
    }

    pub const fn tagged_count(&self) -> u32 {
        self.tagged_count
    }

    pub const fn sort_order(&self) -> Option<SortOrder> {
        self.sort_order
    }

    pub const fn sort_reversed(&self) -> bool {
        self.sort_reversed
    }

    pub const fn preview_mode(&self) -> PreviewMode {
        self.preview_mode
    }

    pub const fn preview_view(&self) -> PreviewView {
        self.preview_view
    }

    pub const fn preview_visible(&self) -> bool {
        self.preview_visible
    }

    /// Returns the outer preview border rectangle in pane coordinates (zeroed
    /// when hidden).
    pub const fn preview_box(&self) -> Rect {
        self.preview_box
    }

    /// Returns the preview interior rectangle in pane coordinates (zeroed when
    /// hidden).
    pub const fn preview_inner(&self) -> Rect {
        self.preview_inner
    }

    /// Returns `true` when more preview slots exist off the left edge.
    pub const fn preview_scroll_left(&self) -> bool {
        self.preview_scroll_left
    }

    /// Returns `true` when more preview slots exist off the right edge.
    pub const fn preview_scroll_right(&self) -> bool {
        self.preview_scroll_right
    }

    /// Returns whether the preview area holds pane slots, text lines or
    /// nothing.
    pub const fn preview_kind(&self) -> TreePreviewKind {
        self.preview_kind
    }

    /// Returns `true` in `choose-client` preview when the previewed client's
    /// status bar sits at the top of [`Self::preview_inner`] instead of the
    /// bottom.
    pub const fn preview_client_status_at_top(&self) -> bool {
        self.preview_client_status_at_top
    }

    /// Returns `true` when `-h` hides the chooser's own pane from previews.
    pub const fn hide_preview_this_pane(&self) -> bool {
        self.hide_preview_this_pane
    }

    pub const fn filter_active(&self) -> bool {
        self.filter_active
    }

    pub const fn filter_no_matches(&self) -> bool {
        self.filter_no_matches
    }

    pub fn filter(&self) -> &[u8] {
        &self.filter
    }

    pub const fn search_active(&self) -> bool {
        self.search_active
    }

    pub const fn search_backward(&self) -> bool {
        self.search_backward
    }

    pub const fn search_icase(&self) -> bool {
        self.search_icase
    }

    pub fn search(&self) -> &[u8] {
        &self.search
    }

    pub const fn has_prompt(&self) -> bool {
        self.has_prompt
    }

    /// Returns `true` when the chooser's inline prompt sits on row `0` rather
    /// than the bottom row.
    pub const fn prompt_top(&self) -> bool {
        self.prompt_top
    }

    pub const fn help_visible(&self) -> bool {
        self.help_visible
    }

    /// Returns the centered help box rectangle in pane coordinates (zeroed
    /// when hidden or when the pane is too small to fit it).
    pub const fn help_box(&self) -> Rect {
        self.help_box
    }

    /// Returns a tmux layout-quirk fix triggered while building this view, if
    /// any.
    pub const fn fix(&self) -> Option<TreeFix> {
        self.fix
    }

    /// Returns identifiers of tmux `customize-mode` quirk fixes triggered
    /// while building this view.
    pub fn customize_fixes(&self) -> &[&'static str] {
        &self.customize_fixes
    }

    pub const fn selection_style(&self) -> CellStyle {
        self.selection_style
    }

    pub const fn border_style(&self) -> CellStyle {
        self.border_style
    }

    /// Returns the visible list rows in top-to-bottom order.
    pub fn rows(&self) -> &[TreeViewRow] {
        &self.rows[..self.row_count]
    }

    pub fn preview_title(&self) -> &[u8] {
        &self.preview_title
    }

    /// Returns pane or client preview boxes when [`Self::preview_kind`] is
    /// [`TreePreviewKind::PaneSlots`].
    pub fn preview_slots(&self) -> &[TreePreviewSlot] {
        &self.preview_slots[..self.preview_slot_count]
    }

    /// Returns styled preview text lines, or client status-bar rows during a
    /// `choose-client` slot preview.
    pub fn preview_lines(&self) -> &[StatusDrawBuffer] {
        &self.preview_lines[..self.preview_line_count]
    }

    /// Returns the styled key-binding help lines for [`Self::help_box`] (empty
    /// when hidden or when the pane is too small).
    pub fn help_lines(&self) -> &[StatusDrawBuffer] {
        &self.help_lines[..self.help_line_count]
    }

    /// Returns the centered editor-waiting box while an external editor is
    /// running for `choose-buffer` or `customize-mode`, or `None` if not
    /// waiting or if the pane is too small.
    pub const fn waiting_box(&self) -> Option<TreeWaitingBox> {
        self.waiting_box
    }

    pub fn waiting_text(&self) -> &[u8] {
        &self.waiting_text
    }
}

const fn empty_rect() -> Rect {
    Rect {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    }
}

pub(crate) fn session_details(stores: &Stores, session: SessionId) -> Option<SessionDetails<'_>> {
    let snap = stores.state.session(session)?;
    let attached_count = stores.state.session_attached_count(session).unwrap_or(0);
    let created_sec = stores.state.session_created(session).map_or(0, |s| s.sec);
    let activity_sec = stores.state.session_activity(session).map_or(0, |s| s.sec);
    let group = stores.state.session_group_of(session);
    let last_window_index = stores.state.session_last_window_index(session);
    Some(SessionDetails {
        id: snap.id,
        name: snap.name,
        group,
        window_count: snap.window_count,
        current_window_index: snap.current_window_index,
        last_window_index,
        attached_count,
        default_width: snap.default_width,
        default_height: snap.default_height,
        created_sec,
        activity_sec,
    })
}

pub(crate) fn client_details(stores: &Stores, client: ClientId) -> Option<ClientDetails<'_>> {
    let snap = stores.state.client(client)?;
    let meta = stores.client_meta(client)?;
    let cs = stores.client_store.get(client);
    let created_sec = cs.map_or(0, |c| i64::try_from(c.created_ms / 1_000).unwrap_or(0));
    let has_message = stores.modes.client_message(client).is_some()
        || stores.alerts.client_message(client).is_some();
    Some(ClientDetails {
        id: snap.id,
        name: snap.name,
        tty: snap.tty,
        kind: meta.kind,
        session: snap.session,
        last_session: meta.last_session,
        width: meta.width,
        height: meta.height,
        cell_width: cs.map_or(0, |c| c.cell_width),
        cell_height: cs.map_or(0, |c| c.cell_height),
        flags: cs.map_or(ClientFlags::NONE, |c| c.flags),
        features: meta.features,
        theme: cs.and_then(|c| c.theme),
        created_sec,
        activity_sec: snap.activity.sec,
        activity_usec: snap.activity.usec,
        pan: cs.map_or_else(ClientPanState::default, |c| c.pan),
        has_menu: stores
            .client_current_window(client)
            .is_some_and(|wid| stores.modes.has_window_menu(wid)),
        has_popup: stores.modes.client_popup(client).is_some(),
        has_prompt: stores.modes.client_prompt(client).is_some(),
        has_message,
    })
}

pub(crate) fn pane_mode_info(stores: &Stores, pane: PaneId) -> Option<PaneModeInfo> {
    let _ = stores.state.pane(pane)?;
    let top = stores.modes.pane_top_mode(pane);
    let depth = stores.modes.pane_mode_depth(pane);
    let has_prompt = stores.modes.has_pane_prompt(pane) || top == Some(PaneModeKind::Switch);
    Some(PaneModeInfo {
        top,
        depth,
        has_prompt,
    })
}

pub(crate) fn pane_clock_settings_with_scratch(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    scratch: &mut StyleScratch,
) -> Option<PaneClockSettings> {
    let snap = stores.state.pane(pane)?;
    let win_node = OptNode::Window(OptWindowId(snap.window.raw()));
    let target = pane_format_target(stores, pane, snap.window);
    let mut palette = ThemePalette::for_window(stores, snap.window, &[], ExpandJobMode::ReadOnly);
    let colour = resolve_colour_option(
        stores,
        now_ms,
        win_node,
        b"clock-mode-colour",
        target,
        &[],
        &mut palette,
        &mut scratch.expand,
        &mut scratch.theme,
    )
    .unwrap_or(Colour::DEFAULT);
    let style_choice = read_choice(&stores.options, win_node, b"clock-mode-style", 1);
    Some(PaneClockSettings {
        colour,
        style: ClockModeStyle::from_choice(style_choice),
    })
}

fn resolve_copy_style(
    stores: &Stores,
    now_ms: u64,
    node: OptNode,
    name: &[u8],
    target: FormatTarget<'_>,
    palette: &mut ThemePalette,
    sc: &mut StyleScratch,
) -> CellStyle {
    let raw = read_string(&stores.options, node, name).unwrap_or(b"");
    let cell = resolve_style_bytes(
        stores,
        now_ms,
        raw,
        target,
        &[],
        ExpandJobMode::ReadOnly,
        &mut sc.expand,
    )
    .unwrap_or(CellStyle::DEFAULT);
    palette
        .resolve_style(stores, now_ms, cell, &mut sc.theme)
        .unwrap_or(cell)
}

pub(crate) fn pane_copy_view_with_scratch<'a>(
    stores: &'a Stores,
    pane: PaneId,
    now_ms: u64,
    scratch: &mut StyleScratch,
) -> Option<PaneCopySettingsView<'a>> {
    let snap = stores.state.pane(pane)?;
    let copy_state = stores.modes.pane_copy_mode(pane)?;
    let pane_node = OptNode::Pane(OptPaneId(pane.raw()));
    let win_node = OptNode::Window(OptWindowId(snap.window.raw()));
    let session_node = session_node_for_window(stores, snap.window);
    let target = pane_format_target(stores, pane, snap.window);
    let mut palette = ThemePalette::for_window(stores, snap.window, &[], ExpandJobMode::ReadOnly);
    let mut style = |name: &[u8]| {
        resolve_copy_style(
            stores,
            now_ms,
            win_node,
            name,
            target,
            &mut palette,
            scratch,
        )
    };
    let mode_style = style(b"mode-style");
    let selection_style = style(b"copy-mode-selection-style");
    let match_style = style(b"copy-mode-match-style");
    let current_match_style = style(b"copy-mode-current-match-style");
    let mark_style = style(b"copy-mode-mark-style");
    let position_style = style(b"copy-mode-position-style");
    let line_number_style = style(b"copy-mode-line-number-style");
    let current_line_number_style = style(b"copy-mode-current-line-number-style");
    let current_line_style = style(b"copy-mode-current-line-style");
    let wrap_search = read_flag(&stores.options, win_node, b"wrap-search", true);
    let word_separators =
        read_string(&stores.options, session_node, b"word-separators").unwrap_or(b"");
    let position_format =
        read_string(&stores.options, pane_node, b"copy-mode-position-format").unwrap_or(b"");
    Some(PaneCopySettingsView {
        settings: &copy_state.settings,
        source_pane: copy_state.source_pane,
        repeat_prefix: copy_state.repeat_prefix,
        wrap_search,
        word_separators,
        position_format,
        mode_style,
        selection_style,
        match_style,
        current_match_style,
        mark_style,
        position_style,
        line_number_style,
        current_line_number_style,
        current_line_style,
    })
}

pub(crate) fn pane_copy_option_strings(stores: &Stores, pane: PaneId) -> Option<(&[u8], &[u8])> {
    let snap = stores.state.pane(pane)?;
    let _ = stores.modes.pane_copy_mode(pane)?;
    let pane_node = OptNode::Pane(OptPaneId(pane.raw()));
    let session_node = session_node_for_window(stores, snap.window);
    let word_separators =
        read_string(&stores.options, session_node, b"word-separators").unwrap_or(b"");
    let position_format =
        read_string(&stores.options, pane_node, b"copy-mode-position-format").unwrap_or(b"");
    Some((word_separators, position_format))
}

pub(crate) fn build_client_prompt_view(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    width: u32,
    out: &mut PromptViewBuffer,
) -> Result<bool, ClientViewError> {
    out.clear();
    match build_client_prompt_view_inner(stores, client, now_ms, width, out) {
        Ok(present) => Ok(present),
        Err(err) => {
            out.clear();
            Err(err)
        }
    }
}

fn build_client_prompt_view_inner(
    stores: &Stores,
    client: ClientId,
    now_ms: u64,
    width: u32,
    out: &mut PromptViewBuffer,
) -> Result<bool, ClientViewError> {
    let Some(client_snap) = stores.state.client(client) else {
        return Err(ClientViewError::ClientNotFound(client));
    };
    let Some(meta) = stores.client_meta(client) else {
        return Err(ClientViewError::ClientNotFound(client));
    };
    let Some(active_prompt) = stores.modes.client_prompt(client) else {
        return Ok(false);
    };
    let cs = stores.client_store.get(client);
    let session = client_snap.session;
    let session_node = session_opt_node(session);
    let status_position = read_status_position(&stores.options, session_node);
    let raw_lines = read_status_lines(stores, cs.map(|c| c.flags), session_node);
    let status_bar = status_bar_layout(meta.height, raw_lines, status_position)?;
    let (window_index, window) = resolve_client_window(&stores.state, session);
    let active_pane = window
        .and_then(|wid| stores.state.window(wid))
        .map(|w| w.active_pane);
    let base_target = make_target(client, session, window_index, window, active_pane);
    let message_line = read_choice(&stores.options, session_node, b"message-line", 0);
    let row = status_prompt_screen_row(&status_bar, status_position, meta.height, message_line);
    let style_raw = read_string(&stores.options, session_node, b"message-style").unwrap_or(b"");
    let parsed_area = parse_expanded_style(
        stores,
        now_ms,
        style_raw,
        base_target,
        &[],
        ExpandJobMode::ReadOnly,
        &mut out.expand_scratch,
    )?;
    let draw_width = if width == 0 { meta.width } else { width };
    let (area_x, area_width) = compute_message_area(&parsed_area, draw_width);
    let mut palette = ThemePalette::new(stores, client, &[], ExpandJobMode::ReadOnly);
    populate_prompt_view(
        stores,
        now_ms,
        session_node,
        base_target,
        active_prompt.prompt(),
        false,
        client.raw(),
        row,
        area_x,
        area_width,
        &mut palette,
        out,
    )?;
    Ok(true)
}

pub(crate) fn build_pane_prompt_view(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    width: u32,
    height: u32,
    out: &mut PromptViewBuffer,
) -> Result<bool, ClientViewError> {
    out.clear();
    match build_pane_prompt_view_inner(stores, pane, now_ms, width, height, out) {
        Ok(present) => Ok(present),
        Err(err) => {
            out.clear();
            Err(err)
        }
    }
}

fn build_pane_prompt_view_inner(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    width: u32,
    height: u32,
    out: &mut PromptViewBuffer,
) -> Result<bool, ClientViewError> {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return Ok(false);
    };
    let (prompt, prompt_edge) = if let Some(active) = stores.modes.pane_prompt(pane) {
        (active.prompt(), active.tree_prompt_edge())
    } else if let Some(sw) = stores.modes.pane_switch_state(pane) {
        (&sw.prompt, Some(crate::modes::TreePromptEdge::Bottom))
    } else {
        return Ok(false);
    };
    let session_node = session_node_for_window(stores, pane_snap.window);
    let draw_w = if width == 0 {
        pane_snap.rect.width
    } else {
        width
    };
    let draw_h = if height == 0 {
        pane_snap.rect.height
    } else {
        height
    };
    let prompt_top = match prompt_edge {
        Some(crate::modes::TreePromptEdge::Top) => true,
        Some(crate::modes::TreePromptEdge::Bottom) => false,
        None => read_status_position(&stores.options, session_node) == StatusPosition::Top,
    };
    let row = if prompt_top {
        0
    } else {
        draw_h.saturating_sub(1)
    };
    let target = pane_format_target(stores, pane, pane_snap.window);
    let mut palette =
        ThemePalette::for_window(stores, pane_snap.window, &[], ExpandJobMode::ReadOnly);
    populate_prompt_view(
        stores,
        now_ms,
        session_node,
        target,
        prompt,
        true,
        pane.raw(),
        row,
        0,
        draw_w,
        &mut palette,
        out,
    )?;
    Ok(true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates PromptViewBuffer into reusable scratch without warm allocations"
)]
fn populate_prompt_view(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    prompt: &Prompt,
    owner_is_pane: bool,
    owner_id: u32,
    row: u32,
    area_x: u32,
    area_width: u32,
    palette: &mut ThemePalette,
    out: &mut PromptViewBuffer,
) -> Result<(), ClientViewError> {
    let (flags, align, effective_cell, effective_fill) = expand_prompt_view_label(
        stores,
        now_ms,
        session_node,
        base_target,
        prompt,
        palette,
        out,
    )?;
    finish_prompt_view_draw(
        stores,
        now_ms,
        prompt,
        flags,
        owner_is_pane,
        owner_id,
        row,
        area_x,
        area_width,
        align,
        effective_cell,
        effective_fill,
        palette,
        out,
    )
}

fn expand_prompt_view_label(
    stores: &Stores,
    now_ms: u64,
    session_node: OptNode,
    base_target: FormatTarget<'_>,
    prompt: &Prompt,
    palette: &mut ThemePalette,
    out: &mut PromptViewBuffer,
) -> Result<(PromptFlags, StyleAlign, CellStyle, Colour), ClientViewError> {
    let is_cmd_mode = prompt.mode() == PromptMode::ViCommand
        || prompt.flags().contains(PromptFlags::COMMAND_MODE);
    let mut flags = prompt.flags();
    if is_cmd_mode {
        flags.insert(PromptFlags::COMMAND_MODE);
    }
    out.flags_scratch.clear();
    flags.format_into(&mut out.flags_scratch);
    prompt.write_text(&mut out.text);
    let cmd_prompt_val: &[u8] = if is_cmd_mode { b"1" } else { b"0" };
    let prompt_type_val = prompt.prompt_type().as_str().as_bytes();
    let style_opt = if is_cmd_mode {
        b"message-command-style".as_slice()
    } else {
        b"message-style".as_slice()
    };
    let style_raw = read_string(&stores.options, session_node, style_opt).unwrap_or(b"");
    let style_locals: [(&[u8], &[u8]); 4] = [
        (b"prompt_input", out.text.as_slice()),
        (b"prompt_flags", out.flags_scratch.as_slice()),
        (b"prompt_type", prompt_type_val),
        (b"command_prompt", cmd_prompt_val),
    ];
    let parsed_style = parse_expanded_style_with_locals(
        stores,
        now_ms,
        style_raw,
        base_target,
        &style_locals,
        &[],
        palette.job_mode(),
        &mut out.expand_scratch,
    )?;
    let effective_cell =
        palette.resolve_style(stores, now_ms, parsed_style.cell, &mut out.theme_scratch)?;
    let effective_fill =
        palette.resolve(stores, now_ms, parsed_style.fill, &mut out.theme_scratch)?;
    let prompt_jobs = ExpandJobSpec::from_target(palette.job_mode());
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        prompt.label(),
        base_target,
        &style_locals,
        &[],
        STATUS_EXPAND_FLAGS,
        prompt_jobs,
        &mut out.label,
    )?;
    let msg_fmt =
        read_string(&stores.options, session_node, b"message-format").unwrap_or(b"#{message}");
    let label_locals = [
        (b"message".as_slice(), out.label.as_slice()),
        (b"prompt_input", out.text.as_slice()),
        (b"prompt_flags", out.flags_scratch.as_slice()),
        (b"prompt_type", prompt_type_val),
        (b"command_prompt", cmd_prompt_val),
    ];
    expand_into_scratch_with_jobs(
        stores,
        now_ms,
        msg_fmt,
        base_target,
        &label_locals,
        &[],
        STATUS_EXPAND_FLAGS,
        prompt_jobs,
        &mut out.expand_scratch,
    )?;
    Ok((flags, parsed_style.align, effective_cell, effective_fill))
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws prompt line and fills metadata fields into PromptViewBuffer"
)]
fn finish_prompt_view_draw(
    stores: &Stores,
    now_ms: u64,
    prompt: &Prompt,
    flags: PromptFlags,
    owner_is_pane: bool,
    owner_id: u32,
    row: u32,
    area_x: u32,
    area_width: u32,
    align: StyleAlign,
    effective_cell: CellStyle,
    effective_fill: Colour,
    palette: &mut ThemePalette,
    out: &mut PromptViewBuffer,
) -> Result<(), ClientViewError> {
    let label_width = format_width(&out.expand_scratch)?.min(area_width);
    let avail = area_width.saturating_sub(label_width);
    let metrics = prompt.render_into(b"", avail, &mut out.input_scratch);
    let _ = prompt.render_into(&out.label, area_width, &mut out.rendered);
    let content_width = label_width
        .saturating_add(multiplexer_text::width::bytes(&out.input_scratch))
        .min(area_width);
    let content_offset = match align {
        StyleAlign::Centre | StyleAlign::AbsoluteCentre => {
            area_width.saturating_sub(content_width) / 2
        }
        StyleAlign::Right => area_width.saturating_sub(content_width),
        StyleAlign::Default | StyleAlign::Left => 0,
    };
    write_override_prefix(&mut out.composed_scratch, effective_fill, align);
    out.composed_scratch.extend_from_slice(&out.expand_scratch);
    out.composed_scratch.extend_from_slice(b"#[default]");
    append_escaped_hashes(&out.input_scratch, &mut out.composed_scratch);
    let draw_input = StatusDrawInput {
        expanded: &out.composed_scratch,
        width: area_width,
        base_style: effective_cell,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&draw_input, &mut out.draw)?;
    palette.resolve_draw(stores, now_ms, &mut out.draw, &mut out.theme_scratch)?;
    out.owner_is_pane = owner_is_pane;
    out.owner_id = owner_id;
    out.row = row;
    out.area_x = area_x;
    out.area_width = area_width;
    out.cursor = prompt.cursor();
    out.cursor_column = content_offset
        .saturating_add(label_width)
        .saturating_add(metrics.cursor_column);
    out.mode = prompt.mode();
    out.prompt_type = prompt.prompt_type();
    out.flags = flags;
    out.style = effective_cell;
    Ok(())
}

pub(crate) fn build_pane_switch_view(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    width: u32,
    height: u32,
    out: &mut SwitchViewBuffer,
) -> Result<bool, ClientViewError> {
    out.clear();
    match build_pane_switch_view_inner(stores, pane, now_ms, width, height, out) {
        Ok(present) => Ok(present),
        Err(err) => {
            out.clear();
            Err(err)
        }
    }
}

fn build_pane_switch_view_inner(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    width: u32,
    height: u32,
    out: &mut SwitchViewBuffer,
) -> Result<bool, ClientViewError> {
    let Some(pane_snap) = stores.state.pane(pane) else {
        return Ok(false);
    };
    let Some(sw) = stores.modes.pane_switch_state(pane) else {
        return Ok(false);
    };
    let draw_w = if width == 0 {
        pane_snap.rect.width
    } else {
        width
    };
    let draw_h = if height == 0 {
        pane_snap.rect.height
    } else {
        height
    };
    let pane_node = OptNode::Pane(OptPaneId(pane.raw()));
    let env = TreeExpandEnv {
        stores,
        now_ms,
        facts: &[],
        job_mode: ExpandJobMode::ReadOnly,
    };
    let mut palette =
        ThemePalette::for_window(stores, pane_snap.window, &[], ExpandJobMode::ReadOnly);
    let mode_style = resolve_null_tree_style(
        env,
        pane_node,
        b"mode-style",
        &mut palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let match_style = resolve_null_tree_style(
        env,
        pane_node,
        b"switch-mode-match-style",
        &mut palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;

    out.pane = pane;
    out.width = draw_w;
    out.height = draw_h;
    out.total_matches = u32::try_from(sw.matches.len()).unwrap_or(u32::MAX);
    out.offset = sw.offset;
    out.current = sw.current;
    out.mode_style = mode_style;
    out.match_style = match_style;
    out.filter.extend_from_slice(&sw.filter);

    populate_switch_rows(
        stores,
        now_ms,
        sw,
        draw_w,
        draw_h,
        mode_style,
        match_style,
        &mut palette,
        out,
    )?;
    Ok(true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws visible switch-mode rows into reusable SwitchViewBuffer storage"
)]
fn populate_switch_rows(
    stores: &Stores,
    now_ms: u64,
    sw: &SwitchModeState,
    draw_w: u32,
    draw_h: u32,
    mode_style: CellStyle,
    match_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut SwitchViewBuffer,
) -> Result<(), ClientViewError> {
    let list_h = draw_h.saturating_sub(1);
    if draw_w == 0 || list_h == 0 || sw.matches.is_empty() {
        return Ok(());
    }
    let start = (sw.offset as usize).min(sw.matches.len());
    let end = start.saturating_add(list_h as usize).min(sw.matches.len());
    let mut slot = 0usize;
    for match_idx in start..end {
        let Some(&item_idx) = sw.matches.get(match_idx) else {
            continue;
        };
        let Some(item) = sw.items.get(item_idx) else {
            continue;
        };
        if slot == out.rows.len() {
            out.rows.push(SwitchViewRow::empty());
        }
        let match_u32 = u32::try_from(match_idx).unwrap_or(u32::MAX);
        let selected = match_u32 == sw.current;
        let base_style = if selected {
            mode_style
        } else {
            CellStyle::DEFAULT
        };
        let colour_mode = if selected {
            ColourMode::DefaultColours
        } else {
            ColourMode::Normal
        };
        let row = &mut out.rows[slot];
        row.match_index = match_u32;
        row.session = item.session;
        row.window_index = item.window_index;
        row.selected = selected;
        let draw_input = StatusDrawInput {
            expanded: &item.text,
            width: draw_w,
            base_style,
            colour_mode,
        };
        draw_status_line(&draw_input, &mut row.draw)?;
        if !item.matched_cols.is_empty() {
            row.draw
                .apply_style_columns(&item.matched_cols, match_style);
            row.draw.rebuild_spans()?;
        }
        palette.resolve_draw(stores, now_ms, &mut row.draw, &mut out.theme_scratch)?;
        slot += 1;
    }
    out.row_count = slot;
    Ok(())
}

#[derive(Clone, Copy)]
struct TreeExpandEnv<'a, 'f> {
    stores: &'a Stores,
    now_ms: u64,
    facts: &'a [PaneFactAnswer<'f>],
    job_mode: ExpandJobMode,
}

pub(crate) fn build_pane_tree_view_with_facts(
    stores: &Stores,
    pane: PaneId,
    now_ms: u64,
    width: u32,
    height: u32,
    facts: &[PaneFactAnswer<'_>],
    job_mode: ExpandJobMode,
    out: &mut TreeViewBuffer,
) -> Result<bool, ClientViewError> {
    out.clear();
    let env = TreeExpandEnv {
        stores,
        now_ms,
        facts,
        job_mode,
    };
    match build_pane_tree_view_inner(env, pane, width, height, out) {
        Ok(present) => Ok(present),
        Err(err) => {
            out.clear();
            Err(err)
        }
    }
}

fn build_pane_tree_view_inner(
    env: TreeExpandEnv<'_, '_>,
    pane: PaneId,
    width: u32,
    height: u32,
    out: &mut TreeViewBuffer,
) -> Result<bool, ClientViewError> {
    let stores = env.stores;
    let Some(pane_snap) = stores.state.pane(pane) else {
        return Ok(false);
    };
    let Some(mode) = stores.modes.pane_top_mode(pane) else {
        return Ok(false);
    };
    let Some(state) = stores.modes.pane_tree_state(pane) else {
        return Ok(false);
    };
    let draw_w = if width == 0 {
        pane_snap.rect.width
    } else {
        width
    };
    let draw_h = if height == 0 {
        pane_snap.rect.height
    } else {
        height
    };
    let win_node = OptNode::Window(OptWindowId(pane_snap.window.raw()));
    let session_node = session_node_for_window(stores, pane_snap.window);
    let target = pane_format_target(stores, pane, pane_snap.window);
    let mut palette = ThemePalette::for_window(stores, pane_snap.window, env.facts, env.job_mode);
    let (selection_style, border_style) = resolve_tree_styles(env, win_node, &mut palette, out)?;
    let metrics = state.tree.layout_metrics(draw_w, draw_h);
    let current = state.tree.current_line();
    fill_tree_view_header(
        stores,
        pane,
        mode,
        state,
        session_node,
        &metrics,
        current,
        draw_w,
        draw_h,
        selection_style,
        border_style,
        out,
    );
    populate_tree_rows(
        env,
        state,
        target,
        draw_w,
        &metrics,
        current,
        selection_style,
        &mut palette,
        out,
    )?;
    populate_tree_extras(
        env,
        pane,
        pane_snap.window,
        mode,
        state,
        target,
        draw_w,
        draw_h,
        border_style,
        &mut palette,
        out,
    )?;
    Ok(true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates preview area and help overlay for one tree view"
)]
fn populate_tree_extras(
    env: TreeExpandEnv<'_, '_>,
    pane: PaneId,
    window: WindowId,
    mode: PaneModeKind,
    state: &TreeModeState,
    target: FormatTarget<'_>,
    draw_w: u32,
    draw_h: u32,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    if out.preview_visible {
        state
            .tree
            .write_preview_title(draw_w, &mut out.preview_title);
        populate_tree_preview(env, pane, window, mode, state, border_style, palette, out)?;
    }
    if out.help_visible {
        populate_tree_help(env, mode, target, draw_w, draw_h, palette, out)?;
    }
    populate_tree_waiting_box(env.stores, pane, mode, draw_w, draw_h, out);
    Ok(())
}

fn populate_tree_waiting_box(
    stores: &Stores,
    pane: PaneId,
    mode: PaneModeKind,
    draw_w: u32,
    draw_h: u32,
    out: &mut TreeViewBuffer,
) {
    if !matches!(mode, PaneModeKind::Buffer | PaneModeKind::Customize) {
        return;
    }
    let Some(editor_pid) = stores.modes.pane_editor_pid(pane) else {
        return;
    };
    if draw_w == 0 || draw_h == 0 {
        return;
    }
    out.waiting_text.clear();
    match editor_pid {
        crate::modes::PaneEditorPid::Running(pid) => {
            out.waiting_text
                .extend_from_slice(b"WAITING FOR EDITOR (PID ");
            push_u32_decimal(&mut out.waiting_text, pid);
            out.waiting_text.push(b')');
        }
        crate::modes::PaneEditorPid::Pending => {
            out.waiting_text.extend_from_slice(b"WAITING FOR EDITOR");
        }
    }
    let text_len = u32::try_from(out.waiting_text.len()).unwrap_or(u32::MAX);
    let box_w = text_len.saturating_add(4);
    let box_h = 3;
    if draw_w < box_w || draw_h < box_h {
        out.waiting_text.clear();
        return;
    }
    let x = (draw_w - box_w).div_euclid(2);
    let y = (draw_h - box_h).div_euclid(2);
    let text_x = x.saturating_add((box_w - text_len).div_euclid(2));
    let text_y = y.saturating_add(1);
    out.waiting_box = Some(TreeWaitingBox {
        rect: Rect {
            x,
            y,
            width: box_w,
            height: box_h,
        },
        text_x,
        text_y,
        style: CellStyle::DEFAULT,
    });
}

fn push_u32_decimal(out: &mut Vec<u8>, mut value: u32) {
    let mut digits = [0u8; 10];
    let mut len = 0usize;
    loop {
        digits[len] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        len += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while len > 0 {
        len -= 1;
        out.push(digits[len]);
    }
}

fn resolve_null_tree_style(
    env: TreeExpandEnv<'_, '_>,
    opt_node: OptNode,
    opt_name: &[u8],
    palette: &mut ThemePalette,
    expand_scratch: &mut Vec<u8>,
    theme_scratch: &mut Vec<u8>,
) -> Result<CellStyle, ClientViewError> {
    let jobs = ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, ExpandJobTag::None);
    let raw = read_string(&env.stores.options, opt_node, opt_name).unwrap_or(b"");
    let style = resolve_style_bytes_with_options(
        env.stores,
        env.now_ms,
        raw,
        FormatTarget::empty(),
        env.facts,
        NO_JOBS_FLAGS,
        jobs,
        expand_scratch,
    )?;
    palette.resolve_style(env.stores, env.now_ms, style, theme_scratch)
}

fn resolve_tree_styles(
    env: TreeExpandEnv<'_, '_>,
    win_node: OptNode,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(CellStyle, CellStyle), ClientViewError> {
    let selection_style = resolve_null_tree_style(
        env,
        win_node,
        b"tree-mode-selection-style",
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let border_style = resolve_null_tree_style(
        env,
        win_node,
        b"tree-mode-border-style",
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    Ok((selection_style, border_style))
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates TreeViewBuffer metadata fields from tree layout metrics"
)]
fn fill_tree_view_header(
    stores: &Stores,
    pane: PaneId,
    mode: PaneModeKind,
    state: &TreeModeState,
    session_node: OptNode,
    metrics: &TreeLayoutMetrics,
    current: Option<u32>,
    draw_w: u32,
    draw_h: u32,
    selection_style: CellStyle,
    border_style: CellStyle,
    out: &mut TreeViewBuffer,
) {
    out.pane = pane;
    out.mode = mode;
    out.width = draw_w;
    out.height = draw_h;
    out.list_height = metrics.tree_height;
    out.total_lines = state.tree.line_count();
    out.offset = metrics.offset;
    out.current = current;
    out.tagged_count = state.tree.tagged_count();
    out.sort_order = state.tree.sort_order();
    out.sort_reversed = state.tree.sort_direction() == SortDirection::Reversed;
    out.preview_mode = state.tree.preview();
    out.preview_view = state.tree.preview_view();
    out.hide_preview_this_pane = state.hide_preview_this_pane;
    out.preview_visible = metrics.preview_box.is_some();
    out.preview_box = metrics.preview_box.map_or_else(empty_rect, to_layout_rect);
    out.preview_inner = metrics
        .preview_inner
        .map_or_else(empty_rect, to_layout_rect);
    if let Some(filter) = state.tree.filter() {
        out.filter_active = true;
        out.filter.extend_from_slice(filter);
    }
    out.filter_no_matches = state.tree.filter_no_matches();
    if let Some(search) = state.tree.search() {
        out.search_active = true;
        out.search.extend_from_slice(search);
    }
    out.search_backward = state.tree.search_direction() == SearchDirection::Backward;
    out.search_icase = state.tree.search_icase();
    out.has_prompt = stores.modes.has_pane_prompt(pane);
    out.prompt_top = match stores
        .modes
        .pane_prompt(pane)
        .and_then(crate::modes::ActivePrompt::tree_prompt_edge)
    {
        Some(crate::modes::TreePromptEdge::Top) => true,
        Some(crate::modes::TreePromptEdge::Bottom) => false,
        None => read_status_position(&stores.options, session_node) == StatusPosition::Top,
    };
    out.help_visible = state.tree.help_visible();
    out.fix = metrics.fix;
    out.customize_fixes.clear();
    out.customize_fixes
        .extend_from_slice(&state.customize_fixes);
    out.selection_style = selection_style;
    out.border_style = border_style;
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws visible mode-tree rows matching mode-tree.c into reusable buffers"
)]
fn populate_tree_rows(
    env: TreeExpandEnv<'_, '_>,
    state: &TreeModeState,
    target: FormatTarget<'_>,
    draw_w: u32,
    metrics: &TreeLayoutMetrics,
    current: Option<u32>,
    selection_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    if draw_w == 0 || metrics.tree_height == 0 || metrics.row_start >= metrics.row_end {
        return Ok(());
    }
    let mut slot = 0usize;
    for line_idx in metrics.row_start..metrics.row_end {
        let Some(vref) = state.tree.visible_line_ref(line_idx) else {
            continue;
        };
        if slot == out.rows.len() {
            out.rows.push(TreeViewRow::empty());
        }
        draw_one_tree_row(
            env,
            target,
            draw_w,
            line_idx,
            current == Some(line_idx),
            metrics,
            selection_style,
            &vref,
            palette,
            out,
            slot,
        )?;
        slot += 1;
    }
    out.row_count = slot;
    Ok(())
}

fn tree_row_styles(
    selected: bool,
    selection_style: CellStyle,
    tagged_fg: Option<Colour>,
) -> (CellStyle, CellStyle, CellStyle, ColourMode) {
    let (bg_style, prefix_base, mut content_base, colour_mode) = if selected {
        (
            CellStyle {
                bg: selection_style.bg,
                ..CellStyle::DEFAULT
            },
            selection_style,
            selection_style,
            ColourMode::DefaultColours,
        )
    } else {
        (
            CellStyle::DEFAULT,
            CellStyle::DEFAULT,
            CellStyle::DEFAULT,
            ColourMode::Normal,
        )
    };
    if let Some(fg) = tagged_fg {
        content_base.fg = fg;
    }
    (bg_style, prefix_base, content_base, colour_mode)
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws one mode-tree row with prefix, aligned name/tag/separator, and text"
)]
fn draw_one_tree_row(
    env: TreeExpandEnv<'_, '_>,
    target: FormatTarget<'_>,
    draw_w: u32,
    line_idx: u32,
    selected: bool,
    metrics: &TreeLayoutMetrics,
    selection_style: CellStyle,
    vref: &VisibleLineRef<'_>,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
    slot: usize,
) -> Result<(), ClientViewError> {
    let prefix_w = expand_tree_row_prefix_and_text(
        env,
        target,
        draw_w,
        selected,
        metrics,
        vref,
        &mut out.row_prefix_scratch,
        &mut out.row_text_scratch,
    )?;
    let left = draw_w.saturating_sub(prefix_w);
    let text_w = format_width(&out.row_text_scratch)?.min(left);
    let after_name = prefix_w.saturating_add(text_w);
    let tagged_fg = vref
        .tagged
        .then(|| {
            palette.resolve(
                env.stores,
                env.now_ms,
                COLOUR_THEME_CYAN,
                &mut out.theme_scratch,
            )
        })
        .transpose()?;
    let (bg_style, prefix_base, content_base, colour_mode) =
        tree_row_styles(selected, selection_style, tagged_fg);
    let row = &mut out.rows[slot];
    row.line_index = line_idx;
    row.depth = vref.depth;
    row.selected = selected;
    row.tagged = vref.tagged;
    row.expanded = vref.expanded;
    row.has_children = vref.has_children;
    row.draw.init_background(draw_w, bg_style)?;
    overlay_tree_row_segments(
        row,
        &mut out.tmp_draw_scratch,
        &out.row_prefix_scratch,
        &out.row_text_scratch,
        vref.text,
        draw_w,
        prefix_w,
        after_name,
        prefix_base,
        content_base,
        colour_mode,
    )?;
    row.draw.rebuild_spans()?;
    palette.resolve_draw(
        env.stores,
        env.now_ms,
        &mut row.draw,
        &mut out.theme_scratch,
    )?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "overlays prefix, name, and item text segments into one mode-tree row"
)]
fn overlay_tree_row_segments(
    row: &mut TreeViewRow,
    tmp: &mut StatusDrawBuffer,
    prefix: &[u8],
    text: &[u8],
    item_text: Option<&[u8]>,
    draw_w: u32,
    prefix_w: u32,
    after_name: u32,
    prefix_base: CellStyle,
    content_base: CellStyle,
    colour_mode: ColourMode,
) -> Result<(), ClientViewError> {
    overlay_tree_segment(
        &mut row.draw,
        tmp,
        prefix,
        0,
        prefix_w,
        prefix_base,
        colour_mode,
    )?;
    let left = draw_w.saturating_sub(prefix_w);
    if left == 0 {
        return Ok(());
    }
    overlay_tree_segment(
        &mut row.draw,
        tmp,
        text,
        prefix_w,
        left,
        content_base,
        colour_mode,
    )?;
    if let Some(item_text) = item_text
        && after_name < draw_w
    {
        overlay_tree_segment(
            &mut row.draw,
            tmp,
            item_text,
            after_name,
            draw_w.saturating_sub(after_name),
            content_base,
            colour_mode,
        )?;
    }
    Ok(())
}

fn overlay_tree_segment(
    dst: &mut StatusDrawBuffer,
    tmp: &mut StatusDrawBuffer,
    expanded: &[u8],
    col: u32,
    width: u32,
    base_style: CellStyle,
    colour_mode: ColourMode,
) -> Result<(), ClientViewError> {
    if width == 0 {
        return Ok(());
    }
    let inp = StatusDrawInput {
        expanded,
        width,
        base_style,
        colour_mode,
    };
    draw_status_line(&inp, tmp)?;
    dst.overlay_from(tmp, col)?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "expands mode-tree row prefix and builds aligned name/tag/separator scratch bytes"
)]
fn expand_tree_row_prefix_and_text(
    env: TreeExpandEnv<'_, '_>,
    target: FormatTarget<'_>,
    draw_w: u32,
    selected: bool,
    metrics: &TreeLayoutMetrics,
    vref: &VisibleLineRef<'_>,
    prefix_scratch: &mut Vec<u8>,
    text_scratch: &mut Vec<u8>,
) -> Result<u32, ClientViewError> {
    let mut keylen_buf = [0u8; 16];
    let mut repeat_buf = [0u8; 16];
    let keylen_str = fmt_u32_stack(metrics.key_column_width, &mut keylen_buf);
    let repeat_str = fmt_u32_stack(vref.depth.saturating_sub(1), &mut repeat_buf);
    let key_str = vref.shortcut.unwrap_or(b"");
    let flat_local: [(&[u8], &[u8]); 10] = [
        (b"mode_tree_key", key_str),
        (b"mode_tree_key_width", keylen_str),
        (b"mode_tree_selected", bool_digit(selected)),
        (b"mode_tree_repeat", repeat_str),
        (b"mode_tree_branch", bool_digit(vref.depth > 0)),
        (
            b"mode_tree_parent_last",
            bool_digit(vref.depth > 0 && vref.parent_last),
        ),
        (b"mode_tree_has_children", bool_digit(vref.has_children)),
        (b"mode_tree_last", bool_digit(vref.last)),
        (b"mode_tree_expanded", bool_digit(vref.expanded)),
        (b"mode_tree_flat", bool_digit(vref.flat)),
    ];
    expand_into_scratch_with_jobs(
        env.stores,
        env.now_ms,
        TREE_PREFIX_FORMAT,
        target,
        &flat_local,
        env.facts,
        Flags::PLAIN,
        ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
        prefix_scratch,
    )?;
    let prefix_w = format_width(prefix_scratch)?.min(draw_w);

    text_scratch.clear();
    let align_w = metrics
        .align_widths
        .get(vref.depth as usize)
        .copied()
        .unwrap_or(0) as usize;
    let pad = align_w.saturating_sub(vref.name.len());
    match vref.align {
        Align::Right => {
            text_scratch.extend(std::iter::repeat_n(b' ', pad));
            text_scratch.extend_from_slice(vref.name);
        }
        Align::Left => {
            text_scratch.extend_from_slice(vref.name);
            text_scratch.extend(std::iter::repeat_n(b' ', pad));
        }
        Align::None => text_scratch.extend_from_slice(vref.name),
    }
    if vref.tagged {
        text_scratch.push(b'*');
    }
    if vref.text.is_some() {
        text_scratch.extend_from_slice(b"#[fg=themelightgrey]: #[default]");
    }
    Ok(prefix_w)
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches mode-tree preview rendering across tree, buffer, client, and customize modes"
)]
fn populate_tree_preview(
    env: TreeExpandEnv<'_, '_>,
    host_pane: PaneId,
    host_window: WindowId,
    mode: PaneModeKind,
    state: &TreeModeState,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let inner = out.preview_inner;
    if inner.width == 0 || inner.height == 0 {
        return Ok(());
    }
    let Some((item_id, _, _)) = state.tree.current_preview_item() else {
        return Ok(());
    };
    let Some((_, meta)) = state.meta.iter().find(|(id, _)| *id == item_id) else {
        return Ok(());
    };
    match (mode, meta) {
        (PaneModeKind::Tree, TreeMeta::Tree(item)) => {
            if state.tree.preview_view() == PreviewView::Info {
                populate_tree_info_lines(env, item, inner, border_style, palette, out)?;
            } else {
                populate_tree_item_slots(
                    env,
                    host_pane,
                    host_window,
                    state,
                    item,
                    inner,
                    border_style,
                    palette,
                    out,
                )?;
            }
        }
        (PaneModeKind::Client, TreeMeta::Client { id: cid }) => {
            if state.tree.preview_view() == PreviewView::Info {
                populate_client_info_lines(env, *cid, inner, palette, out)?;
            } else {
                populate_client_preview_slot(env, host_pane, state, *cid, inner, palette, out)?;
            }
        }
        (PaneModeKind::Buffer, TreeMeta::Buffer(name)) => {
            populate_buffer_preview_lines(env.stores, env.now_ms, name, inner, palette, out)?;
        }
        (PaneModeKind::Customize, TreeMeta::Customize(item)) => {
            populate_customize_preview_lines(env, state, item, inner, palette, out)?;
        }
        _ => {}
    }
    Ok(())
}

fn populate_tree_info_lines(
    env: TreeExpandEnv<'_, '_>,
    item: &TreeItem,
    inner: Rect,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let (sid, win_idx, wid, pid) = resolve_tree_item_targets(env.stores, item);
    let Some(sid) = sid else {
        return Ok(());
    };
    let target = FormatTarget {
        session: Some(sid),
        window_index: win_idx,
        window: wid,
        pane: pid,
        ..FormatTarget::empty()
    };
    let sections: [&[&[u8]]; 3] = match item {
        TreeItem::Pane { .. } => [
            &TREE_PANE_INFO_LINES,
            &TREE_WINDOW_INFO_LINES,
            &TREE_SESSION_INFO_LINES,
        ],
        TreeItem::Window { .. } => [&TREE_WINDOW_INFO_LINES, &TREE_SESSION_INFO_LINES, &[]],
        TreeItem::Session { .. } => [&TREE_SESSION_INFO_LINES, &[], &[]],
    };
    let max_lines = inner.height as usize;
    let time_flags = Flags {
        time: true,
        ..Flags::PLAIN
    };
    let mut emitted_section = false;
    for sec in sections {
        if sec.is_empty() || out.preview_line_count >= max_lines {
            continue;
        }
        if emitted_section {
            push_preview_info_separator(
                env.stores,
                env.now_ms,
                inner.width,
                border_style,
                palette,
                out,
            )?;
        }
        emitted_section = true;
        for &tpl in sec {
            if out.preview_line_count >= max_lines {
                break;
            }
            expand_preview_info_line(env, tpl, target, time_flags, inner.width, palette, out)?;
        }
    }
    fill_info_vline_tail(inner, border_style, out)
}

fn push_preview_info_separator(
    stores: &Stores,
    now_ms: u64,
    width: u32,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    out.line_scratch.clear();
    if width <= STATUS_WIDTH_MAX {
        out.line_scratch.extend_from_slice(b"#[acs]");
        let width_usize = width as usize;
        let left_q = width_usize.min(14);
        out.line_scratch.extend(std::iter::repeat_n(b'q', left_q));
        if width_usize > 14 {
            out.line_scratch.push(b'n');
            out.line_scratch
                .extend(std::iter::repeat_n(b'q', width_usize - 15));
        }
    }
    push_preview_styled_line_from_scratch(stores, now_ms, width, border_style, palette, out)
}

fn fill_info_vline_tail(
    inner: Rect,
    border_style: CellStyle,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    if inner.width <= 14 {
        return Ok(());
    }
    let max_lines = inner.height as usize;
    if out.preview_line_count >= max_lines {
        return Ok(());
    }
    let vline_input = StatusDrawInput {
        expanded: b"#[acs]x",
        width: 1,
        base_style: border_style,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&vline_input, &mut out.tmp_draw_scratch)?;
    while out.preview_line_count < max_lines {
        let slot = out.preview_line_count;
        if slot == out.preview_lines.len() {
            out.preview_lines.push(StatusDrawBuffer::new());
        }
        let row = &mut out.preview_lines[slot];
        row.init_background(inner.width, CellStyle::DEFAULT)?;
        row.overlay_from(&out.tmp_draw_scratch, 14)?;
        row.rebuild_spans()?;
        out.preview_line_count = slot + 1;
        out.preview_kind = TreePreviewKind::Lines;
    }
    Ok(())
}

fn expand_preview_info_line(
    env: TreeExpandEnv<'_, '_>,
    tpl: &[u8],
    target: FormatTarget<'_>,
    flags: Flags,
    width: u32,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    expand_into_scratch_with_jobs(
        env.stores,
        env.now_ms,
        tpl,
        target,
        &[],
        env.facts,
        flags,
        ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
        &mut out.line_scratch,
    )?;
    push_preview_styled_line_from_scratch(
        env.stores,
        env.now_ms,
        width,
        CellStyle::DEFAULT,
        palette,
        out,
    )
}

fn push_preview_styled_line_from_scratch(
    stores: &Stores,
    now_ms: u64,
    width: u32,
    base_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let slot = out.preview_line_count;
    if slot == out.preview_lines.len() {
        out.preview_lines.push(StatusDrawBuffer::new());
    }
    let inp = StatusDrawInput {
        expanded: &out.line_scratch,
        width,
        base_style,
        colour_mode: ColourMode::Normal,
    };
    draw_status_line(&inp, &mut out.preview_lines[slot])?;
    palette.resolve_draw(
        stores,
        now_ms,
        &mut out.preview_lines[slot],
        &mut out.theme_scratch,
    )?;
    out.preview_line_count = slot + 1;
    out.preview_kind = TreePreviewKind::Lines;
    Ok(())
}

fn populate_client_info_lines(
    env: TreeExpandEnv<'_, '_>,
    client: ClientId,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(snap) = env.stores.state.client(client) else {
        return Ok(());
    };
    let (win_idx, wid) = resolve_client_window(&env.stores.state, snap.session);
    let active_pane = wid
        .and_then(|w| env.stores.state.window(w))
        .map(|w| w.active_pane);
    let target = make_target(client, snap.session, win_idx, wid, active_pane);
    let max_lines = inner.height as usize;
    for &tpl in &CLIENT_INFO_LINES {
        if out.preview_line_count >= max_lines {
            break;
        }
        expand_into_scratch_with_jobs(
            env.stores,
            env.now_ms,
            tpl,
            target,
            &[],
            env.facts,
            Flags {
                time: true,
                ..Flags::PLAIN
            },
            ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
            &mut out.line_scratch,
        )?;
        push_preview_styled_line_from_scratch(
            env.stores,
            env.now_ms,
            inner.width,
            CellStyle::DEFAULT,
            palette,
            out,
        )?;
    }
    let border_node = wid.map_or(OptNode::GlobalWindow, |w| {
        OptNode::Window(OptWindowId(w.raw()))
    });
    let client_border_style = resolve_null_tree_style(
        env,
        border_node,
        b"tree-mode-border-style",
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    fill_info_vline_tail(inner, client_border_style, out)
}

fn populate_client_preview_slot(
    env: TreeExpandEnv<'_, '_>,
    host_pane: PaneId,
    state: &TreeModeState,
    client: ClientId,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let stores = env.stores;
    let Some(snap) = stores.state.client(client) else {
        return Ok(());
    };
    let Some(sid) = snap.session else {
        return Ok(());
    };
    let (win_idx, Some(wid)) = resolve_client_window(&stores.state, Some(sid)) else {
        return Ok(());
    };
    let Some(win) = stores.state.window(wid) else {
        return Ok(());
    };
    let mut pane_id = Some(win.active_pane);
    let mut hide_content = false;
    if state.hide_preview_this_pane && pane_id == Some(host_pane) {
        pane_id = stores.state.window_last_pane(wid);
        hide_content = pane_id.is_none();
    }
    let client_border_style = resolve_null_tree_style(
        env,
        OptNode::Window(OptWindowId(wid.raw())),
        b"tree-mode-border-style",
        palette,
        &mut out.expand_scratch,
        &mut out.theme_scratch,
    )?;
    let session_node = session_opt_node(Some(sid));
    let (lines, at, rect) = client_preview_geometry(stores, client, session_node, inner);
    push_client_preview_slot(
        out,
        &ClientPreviewSlotSpec {
            rect,
            pane: pane_id,
            window: wid,
            window_index: win_idx,
            session: sid,
            client,
            hide_content,
            border_style: client_border_style,
            status_at_top: at != 0,
        },
    );
    populate_client_preview_status_lines(
        env,
        client,
        sid,
        win_idx,
        wid,
        win.active_pane,
        session_node,
        lines,
        inner.width,
        palette,
        out,
    )?;
    out.preview_kind = TreePreviewKind::PaneSlots;
    Ok(())
}

fn client_preview_geometry(
    stores: &Stores,
    client: ClientId,
    session_node: OptNode,
    inner: Rect,
) -> (u32, u32, Rect) {
    let client_flags = stores.client_store.get(client).map(|c| c.flags);
    let mut lines = read_status_lines(stores, client_flags, session_node);
    if lines >= inner.height {
        lines = 0;
    }
    let at = if read_status_position(&stores.options, session_node) == StatusPosition::Top {
        lines
    } else {
        0
    };
    let rect = Rect {
        x: inner.x,
        y: inner.y.saturating_add(at),
        width: inner.width,
        height: inner.height.saturating_sub(lines.saturating_add(2)),
    };
    (lines, at, rect)
}

struct ClientPreviewSlotSpec {
    rect: Rect,
    pane: Option<PaneId>,
    window: WindowId,
    window_index: Option<u32>,
    session: SessionId,
    client: ClientId,
    hide_content: bool,
    border_style: CellStyle,
    status_at_top: bool,
}

fn push_client_preview_slot(out: &mut TreeViewBuffer, spec: &ClientPreviewSlotSpec) {
    let slot_idx = out.preview_slot_count;
    if slot_idx == out.preview_slots.len() {
        out.preview_slots.push(TreePreviewSlot::empty());
    }
    let slot = &mut out.preview_slots[slot_idx];
    slot.rect = spec.rect;
    slot.pane = spec.pane;
    slot.window = Some(spec.window);
    slot.window_index = spec.window_index;
    slot.session = Some(spec.session);
    slot.client = Some(spec.client);
    slot.active = true;
    slot.hide_content = spec.hide_content;
    slot.border_style = spec.border_style;
    slot.label_style = CellStyle::DEFAULT;
    slot.has_label = false;
    slot.label_draw.clear();
    out.preview_slot_count = slot_idx + 1;
    out.preview_client_status_at_top = spec.status_at_top;
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws selected client status bar lines for client chooser preview into reusable storage"
)]
fn populate_client_preview_status_lines(
    env: TreeExpandEnv<'_, '_>,
    client: ClientId,
    sid: SessionId,
    win_idx: Option<u32>,
    wid: WindowId,
    active_pane: PaneId,
    session_node: OptNode,
    lines: u32,
    fallback_width: u32,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    if lines == 0 {
        return Ok(());
    }
    let client_width = env
        .stores
        .client_meta(client)
        .map_or(fallback_width, |m| m.width);
    if client_width == 0 {
        return Ok(());
    }
    let target = make_target(client, Some(sid), win_idx, Some(wid), Some(active_pane));
    let status_style = resolve_status_style_with_job_mode(
        env.stores,
        env.now_ms,
        session_node,
        target,
        env.facts,
        env.job_mode,
        &mut out.expand_scratch,
    )?;
    let status_style =
        palette.resolve_style(env.stores, env.now_ms, status_style, &mut out.theme_scratch)?;
    for idx in 0..lines {
        out.line_scratch.clear();
        if let Some(tpl) =
            read_array_string(&env.stores.options, session_node, b"status-format", idx)
        {
            expand_into_scratch_with_jobs(
                env.stores,
                env.now_ms,
                tpl,
                target,
                &[],
                env.facts,
                STATUS_EXPAND_FLAGS,
                ExpandJobSpec::new(
                    env.job_mode,
                    ExpandJobClient::FromTarget,
                    ExpandJobTag::None,
                ),
                &mut out.line_scratch,
            )?;
        }
        push_preview_styled_line_from_scratch(
            env.stores,
            env.now_ms,
            client_width,
            status_style,
            palette,
            out,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "computes choose-tree session, window, or pane preview slots matching window-tree.c"
)]
fn populate_tree_item_slots(
    env: TreeExpandEnv<'_, '_>,
    host_pane: PaneId,
    host_window: WindowId,
    state: &TreeModeState,
    item: &TreeItem,
    inner: Rect,
    border_style: CellStyle,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    match item {
        TreeItem::Pane {
            session_id,
            window_index,
            pane_id,
            ..
        } => {
            let sid = SessionId::new(*session_id);
            let pid = PaneId::new(*pane_id);
            let wid = env
                .stores
                .state
                .window_link(sid, *window_index)
                .map(|l| l.window);
            let slot_idx = out.preview_slot_count;
            if slot_idx == out.preview_slots.len() {
                out.preview_slots.push(TreePreviewSlot::empty());
            }
            let slot = &mut out.preview_slots[slot_idx];
            slot.rect = inner;
            slot.pane = Some(pid);
            slot.window = wid;
            slot.window_index = Some(*window_index);
            slot.session = Some(sid);
            slot.client = None;
            slot.active = wid
                .and_then(|w| env.stores.state.window(w))
                .is_some_and(|w| w.active_pane == pid);
            slot.hide_content = state.hide_preview_this_pane && pid == host_pane;
            slot.border_style = border_style;
            slot.label_style = CellStyle::DEFAULT;
            slot.has_label = false;
            slot.label_draw.clear();
            out.preview_slot_count = slot_idx + 1;
            out.preview_kind = TreePreviewKind::PaneSlots;
            Ok(())
        }
        TreeItem::Session { session_id, .. } => populate_session_preview_slots(
            env,
            host_pane,
            state,
            SessionId::new(*session_id),
            inner,
            palette,
            out,
        ),
        TreeItem::Window {
            session_id,
            window_index,
            ..
        } => populate_window_preview_slots(
            env,
            host_pane,
            host_window,
            state,
            SessionId::new(*session_id),
            *window_index,
            inner,
            palette,
            out,
        ),
    }
}

pub(crate) struct SlotStrip {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) left: bool,
    pub(crate) right: bool,
    pub(crate) each: u32,
    pub(crate) remaining: u32,
}

pub(crate) fn compute_slot_strip(
    total: usize,
    current: usize,
    scroll_offset: i32,
    sx: u32,
) -> Option<SlotStrip> {
    if total == 0 || sx == 0 {
        return None;
    }
    let total_u32 = u32::try_from(total).unwrap_or(u32::MAX);
    let visible = if sx / total_u32 < TREE_PREVIEW_MIN_SLOT_WIDTH {
        (sx / TREE_PREVIEW_MIN_SLOT_WIDTH).max(1) as usize
    } else {
        total
    };
    let visible = visible.min(total);
    let (mut start, mut end) = if current < visible {
        (0, visible)
    } else if current >= total.saturating_sub(visible) {
        (total.saturating_sub(visible), total)
    } else {
        let s = current.saturating_sub(visible / 2);
        (s, s.saturating_add(visible).min(total))
    };
    let min_off = -(i64::try_from(start).unwrap_or(i64::MAX));
    let max_off = i64::try_from(total.saturating_sub(end)).unwrap_or(i64::MAX);
    let clamped = i64::from(scroll_offset).clamp(min_off, max_off);
    start = usize::try_from(i64::try_from(start).unwrap_or(0) + clamped).unwrap_or(0);
    end = usize::try_from(i64::try_from(end).unwrap_or(0) + clamped).unwrap_or(total);
    let mut left = start != 0;
    let mut right = end != total;
    if (left && right && sx <= 6) || ((left || right) && sx <= 3) {
        left = false;
        right = false;
    }
    let usable = if left && right {
        sx - 6
    } else if left || right {
        sx - 3
    } else {
        sx
    };
    let vis_u32 = u32::try_from(visible).unwrap_or(1).max(1);
    let each = usable / vis_u32;
    if each == 0 {
        return None;
    }
    let remaining = usable.saturating_sub(vis_u32.saturating_mul(each));
    Some(SlotStrip {
        start,
        end,
        left,
        right,
        each,
        remaining,
    })
}

pub(crate) struct SessionPreviewSlots {
    pub(crate) current: usize,
    pub(crate) current_window_index: u32,
}

pub(crate) fn collect_session_preview_slots(
    stores: &Stores,
    sid: SessionId,
    out: &mut Vec<WindowLinkSnapshot>,
) -> Option<SessionPreviewSlots> {
    let sess = stores.state.session(sid)?;
    stores.state.collect_session_links(sid, out);
    let current = out
        .iter()
        .position(|l| l.index == sess.current_window_index)
        .unwrap_or(out.len());
    Some(SessionPreviewSlots {
        current,
        current_window_index: sess.current_window_index,
    })
}

pub(crate) struct WindowPreviewSlots {
    pub(crate) current: usize,
    pub(crate) active_pane: PaneId,
}

pub(crate) fn collect_window_preview_slots(
    stores: &Stores,
    window: WindowId,
    hidden_host: Option<(WindowId, PaneId)>,
    out: &mut Vec<PaneId>,
) -> Option<WindowPreviewSlots> {
    let win = stores.state.window(window)?;
    stores.state.collect_window_panes(window, out);
    if let Some((host_win, host_pane)) = hidden_host
        && host_win == window
    {
        out.retain(|&pid| pid != host_pane);
    }
    let current = out
        .iter()
        .position(|&pid| pid == win.active_pane)
        .unwrap_or(out.len());
    Some(WindowPreviewSlots {
        current,
        active_pane: win.active_pane,
    })
}

fn preview_slot_rect(inner: Rect, strip: &SlotStrip, vis_i: usize, pos: usize) -> Rect {
    let vis_u32 = u32::try_from(vis_i).unwrap_or(0);
    let base_x: u32 = if strip.left { 3 } else { 0 };
    let x_off = base_x.saturating_add(vis_u32.saturating_mul(strip.each));
    let slot_w = if pos + 1 == strip.end {
        strip.each.saturating_add(strip.remaining)
    } else {
        strip.each.saturating_sub(1)
    };
    Rect {
        x: inner.x.saturating_add(x_off),
        y: inner.y,
        width: slot_w,
        height: inner.height,
    }
}

fn populate_session_preview_slots(
    env: TreeExpandEnv<'_, '_>,
    host_pane: PaneId,
    state: &TreeModeState,
    sid: SessionId,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let stores = env.stores;
    let Some(slots) = collect_session_preview_slots(stores, sid, &mut out.links_scratch) else {
        return Ok(());
    };
    let total = out.links_scratch.len();
    let Some(strip) = compute_slot_strip(
        total,
        slots.current,
        state.tree.preview_offset(),
        inner.width,
    ) else {
        return Ok(());
    };
    out.preview_scroll_left = strip.left;
    out.preview_scroll_right = strip.right;
    for (vis_i, link_idx) in (strip.start..strip.end).enumerate() {
        let link = out.links_scratch[link_idx];
        let Some(win) = stores.state.window(link.window) else {
            continue;
        };
        let slot_rect = preview_slot_rect(inner, &strip, vis_i, link_idx);
        let target = FormatTarget {
            kind: FormatKind::Window,
            session: Some(sid),
            window_index: Some(link.index),
            window: Some(link.window),
            pane: Some(win.active_pane),
            ..FormatTarget::empty()
        };
        let opt_node = OptNode::Window(OptWindowId(link.window.raw()));
        push_labeled_preview_slot(
            env,
            opt_node,
            target,
            ExpandJobTag::Window(link.window),
            slot_rect,
            Some(win.active_pane),
            Some(link.window),
            Some(link.index),
            Some(sid),
            link.index == slots.current_window_index,
            state.hide_preview_this_pane && win.active_pane == host_pane,
            palette,
            out,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds choose-tree window preview slots matching window_tree_draw_window"
)]
fn populate_window_preview_slots(
    env: TreeExpandEnv<'_, '_>,
    host_pane: PaneId,
    host_window: WindowId,
    state: &TreeModeState,
    sid: SessionId,
    window_index: u32,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let stores = env.stores;
    let Some(link) = stores.state.window_link(sid, window_index) else {
        return Ok(());
    };
    let hidden_host = state
        .hide_preview_this_pane
        .then_some((host_window, host_pane));
    let Some(slots) =
        collect_window_preview_slots(stores, link.window, hidden_host, &mut out.panes_scratch)
    else {
        return Ok(());
    };
    let total = out.panes_scratch.len();
    let Some(strip) = compute_slot_strip(
        total,
        slots.current,
        state.tree.preview_offset(),
        inner.width,
    ) else {
        return Ok(());
    };
    out.preview_scroll_left = strip.left;
    out.preview_scroll_right = strip.right;
    for (vis_i, pane_pos) in (strip.start..strip.end).enumerate() {
        let pid = out.panes_scratch[pane_pos];
        let slot_rect = preview_slot_rect(inner, &strip, vis_i, pane_pos);
        let target = FormatTarget {
            kind: FormatKind::Pane,
            session: Some(sid),
            window_index: Some(window_index),
            window: Some(link.window),
            pane: Some(pid),
            ..FormatTarget::empty()
        };
        let opt_node = OptNode::Pane(OptPaneId(pid.raw()));
        push_labeled_preview_slot(
            env,
            opt_node,
            target,
            ExpandJobTag::Pane(pid),
            slot_rect,
            Some(pid),
            Some(link.window),
            Some(window_index),
            Some(sid),
            pid == slots.active_pane,
            false,
            palette,
            out,
        )?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "populates one preview slot with resolved border, label style, and expanded label"
)]
fn push_labeled_preview_slot(
    env: TreeExpandEnv<'_, '_>,
    opt_node: OptNode,
    target: FormatTarget<'_>,
    job_tag: ExpandJobTag,
    rect: Rect,
    pane: Option<PaneId>,
    window: Option<WindowId>,
    window_index: Option<u32>,
    session: Option<SessionId>,
    active: bool,
    hide_content: bool,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let slot_jobs = ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, job_tag);
    let border_raw =
        read_string(&env.stores.options, opt_node, b"tree-mode-border-style").unwrap_or(b"");
    let raw_border = resolve_style_bytes_with_options(
        env.stores,
        env.now_ms,
        border_raw,
        target,
        env.facts,
        Flags::PLAIN,
        slot_jobs,
        &mut out.expand_scratch,
    )?;
    let border_style =
        palette.resolve_style(env.stores, env.now_ms, raw_border, &mut out.theme_scratch)?;
    let label_raw =
        read_string(&env.stores.options, opt_node, b"tree-mode-preview-style").unwrap_or(b"");
    let raw_label = resolve_style_bytes_with_options(
        env.stores,
        env.now_ms,
        label_raw,
        target,
        env.facts,
        Flags::PLAIN,
        slot_jobs,
        &mut out.expand_scratch,
    )?;
    let mut label_style =
        palette.resolve_style(env.stores, env.now_ms, raw_label, &mut out.theme_scratch)?;
    label_style.bg = border_style.bg;

    let slot_idx = out.preview_slot_count;
    if slot_idx == out.preview_slots.len() {
        out.preview_slots.push(TreePreviewSlot::empty());
    }
    let slot = &mut out.preview_slots[slot_idx];
    slot.rect = rect;
    slot.pane = pane;
    slot.window = window;
    slot.window_index = window_index;
    slot.session = session;
    slot.client = None;
    slot.active = active;
    slot.hide_content = hide_content;
    slot.border_style = border_style;
    slot.label_style = label_style;
    slot.has_label = false;
    slot.label_draw.clear();

    draw_preview_slot_label(
        env,
        opt_node,
        target,
        slot_jobs,
        rect,
        label_style,
        palette,
        slot_idx,
        out,
    )?;
    out.preview_slot_count = slot_idx + 1;
    out.preview_kind = TreePreviewKind::PaneSlots;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws optional formatted preview slot label into reusable buffer"
)]
fn draw_preview_slot_label(
    env: TreeExpandEnv<'_, '_>,
    opt_node: OptNode,
    target: FormatTarget<'_>,
    slot_jobs: ExpandJobSpec,
    rect: Rect,
    label_style: CellStyle,
    palette: &mut ThemePalette,
    slot_idx: usize,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let fmt =
        read_string(&env.stores.options, opt_node, b"tree-mode-preview-format").unwrap_or(b"");
    if fmt.is_empty() {
        return Ok(());
    }
    expand_into_scratch_with_jobs(
        env.stores,
        env.now_ms,
        fmt,
        target,
        &[],
        env.facts,
        Flags::PLAIN,
        slot_jobs,
        &mut out.expand_scratch,
    )?;
    if out.expand_scratch.is_empty() || rect.width < 5 || rect.height < 3 {
        return Ok(());
    }
    let max_label_w = rect.width.saturating_sub(4);
    let label_w = format_width(&out.expand_scratch)?.min(max_label_w);
    if label_w > 0 {
        let slot = &mut out.preview_slots[slot_idx];
        let inp = StatusDrawInput {
            expanded: &out.expand_scratch,
            width: label_w,
            base_style: label_style,
            colour_mode: ColourMode::Normal,
        };
        draw_status_line(&inp, &mut slot.label_draw)?;
        palette.resolve_draw(
            env.stores,
            env.now_ms,
            &mut slot.label_draw,
            &mut out.theme_scratch,
        )?;
        slot.has_label = true;
    }
    Ok(())
}

fn populate_buffer_preview_lines(
    stores: &Stores,
    now_ms: u64,
    name: &[u8],
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(buf) = stores.buffers.get_name(name) else {
        return Ok(());
    };
    let max_lines = inner.height as usize;
    let mut start = 0usize;
    let data = buf.data;
    while out.preview_line_count < max_lines {
        let mut end = start;
        while end < data.len() && data[end] != b'\n' {
            end += 1;
        }
        out.line_scratch.clear();
        escape_buffer_preview_line(&data[start..end], &mut out.line_scratch);
        push_preview_styled_line_from_scratch(
            stores,
            now_ms,
            inner.width,
            CellStyle::DEFAULT,
            palette,
            out,
        )?;
        if end >= data.len() {
            break;
        }
        start = end + 1;
    }
    Ok(())
}

fn escape_buffer_preview_line(slice: &[u8], dst: &mut Vec<u8>) {
    for &byte in slice {
        match byte {
            b'#' => dst.extend_from_slice(b"##"),
            b'\t' => dst.extend_from_slice(b"\\t"),
            b'\r' => dst.extend_from_slice(b"\\r"),
            b'\\' => dst.extend_from_slice(b"\\\\"),
            0x20..=0x7e => dst.push(byte),
            other => {
                dst.push(b'\\');
                dst.push(b'0' + (other >> 6));
                dst.push(b'0' + ((other >> 3) & 7));
                dst.push(b'0' + (other & 7));
            }
        }
    }
}

fn populate_customize_preview_lines(
    env: TreeExpandEnv<'_, '_>,
    state: &TreeModeState,
    item: &CustomizeItem,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    match item {
        CustomizeItem::Section(_) => Ok(()),
        CustomizeItem::KeyBinding { table, key, .. }
        | CustomizeItem::KeyField { table, key, .. } => {
            populate_customize_key_preview(env, table, *key, inner, palette, out)
        }
        CustomizeItem::Environment(env_item) => populate_customize_env_preview(
            env,
            state,
            &env_item.name,
            env_item.scope,
            inner,
            palette,
            out,
        ),
        CustomizeItem::Option(opt) => populate_customize_option_preview(
            env,
            state,
            &opt.name,
            opt.array_key.as_deref(),
            opt.scope,
            inner,
            palette,
            out,
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterText {
    EndLine,
    StayOnLine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SkipTail {
    RequireTwoRows,
    AllowLastRow,
}

#[derive(Clone, Copy)]
struct OptionHookInfo<'a> {
    is_hook: bool,
    is_user_hook: bool,
    is_array: bool,
    monitor: Option<&'a crate::hooks::HookMonitorSpec>,
}

impl OptionHookInfo<'_> {
    const fn is_monitor(self) -> bool {
        self.monitor.is_some()
    }

    const fn is_any_hook(self) -> bool {
        self.is_hook || self.is_monitor() || self.is_user_hook
    }
}

struct CustomizeWriter<'a, 'f, 'p> {
    env: TreeExpandEnv<'a, 'f>,
    width: u32,
    max_lines: usize,
    col: u32,
    palette: &'a mut ThemePalette<'p>,
    out: &'a mut TreeViewBuffer,
}

impl<'a, 'f, 'p> CustomizeWriter<'a, 'f, 'p> {
    fn new(
        env: TreeExpandEnv<'a, 'f>,
        inner: Rect,
        palette: &'a mut ThemePalette<'p>,
        out: &'a mut TreeViewBuffer,
    ) -> Self {
        out.line_scratch.clear();
        Self {
            env,
            width: inner.width,
            max_lines: inner.height as usize,
            col: 0,
            palette,
            out,
        }
    }

    fn flush_line(&mut self) -> Result<(), ClientViewError> {
        if self.out.preview_line_count < self.max_lines {
            push_preview_styled_line_from_scratch(
                self.env.stores,
                self.env.now_ms,
                self.width,
                CellStyle::DEFAULT,
                self.palette,
                self.out,
            )?;
        }
        self.out.line_scratch.clear();
        self.col = 0;
        Ok(())
    }

    fn skip_line(&mut self, tail: SkipTail) -> Result<bool, ClientViewError> {
        if self.out.preview_line_count >= self.max_lines {
            return Ok(false);
        }
        self.flush_line()?;
        let limit = match tail {
            SkipTail::RequireTwoRows => self.max_lines.saturating_sub(1),
            SkipTail::AllowLastRow => self.max_lines,
        };
        Ok(self.out.preview_line_count < limit)
    }

    fn write_text(
        &mut self,
        text: &[u8],
        style_prefix: &[u8],
        after: AfterText,
    ) -> Result<bool, ClientViewError> {
        if self.width == 0 || self.out.preview_line_count >= self.max_lines {
            return Ok(false);
        }
        let mut idx = 0usize;
        loop {
            let (end, next, chunk_w) = wrap_line_slice(text, idx, self.width, self.col);
            if !style_prefix.is_empty() && end > idx {
                self.out.line_scratch.extend_from_slice(style_prefix);
            }
            append_escaped_hashes(&text[idx..end], &mut self.out.line_scratch);
            self.col = self.col.saturating_add(chunk_w);
            idx = next;
            if self.out.preview_line_count + 1 >= self.max_lines || idx >= text.len() {
                break;
            }
            self.flush_line()?;
        }
        let at_bottom = self.out.preview_line_count + 1 >= self.max_lines;
        let line_ends = after == AfterText::EndLine || self.col >= self.width;
        if (at_bottom && line_ends) || idx < text.len() {
            self.flush_line()?;
            return Ok(false);
        }
        if line_ends {
            self.flush_line()?;
        }
        Ok(true)
    }

    fn write_value(&mut self, label: &[u8], value: &[u8]) -> Result<bool, ClientViewError> {
        if !self.write_text(label, b"", AfterText::StayOnLine)? {
            return Ok(false);
        }
        self.write_text(value, b"#[fg=themelightgrey]", AfterText::EndLine)
    }
}

fn next_display_cell(bytes: &[u8], pos: usize) -> (usize, u32) {
    let lead = bytes[pos];
    if lead < 0x80 {
        let w = u32::from((0x20..=0x7e).contains(&lead));
        return (pos + 1, w);
    }
    let max_len = bytes.len().saturating_sub(pos).min(4);
    for len in (2..=max_len).rev() {
        if let Ok(text) = std::str::from_utf8(&bytes[pos..pos + len])
            && let Some(ch) = text.chars().next()
        {
            return (pos + ch.len_utf8(), char_display_width(ch as u32));
        }
    }
    (pos + 1, 1)
}

fn wrap_line_slice(text: &[u8], idx: usize, width: u32, col: u32) -> (usize, usize, u32) {
    let left = width.saturating_sub(col);
    let mut end = idx;
    let mut at = 0u32;
    while end < text.len() {
        if text[end] == b'\n' {
            break;
        }
        let (step_end, ch_w) = next_display_cell(text, end);
        if at.saturating_add(ch_w) > left {
            break;
        }
        at = at.saturating_add(ch_w);
        end = step_end;
    }
    if end == text.len() {
        return (end, end, at);
    }
    if text[end] == b'\n' || text[end] == b' ' {
        return (end, end + 1, at);
    }
    let mut back = end;
    while back > idx {
        if text[back] == b' ' {
            let chunk_w = slice_display_width(&text[idx..back]);
            return (back, back + 1, chunk_w);
        }
        back -= 1;
    }
    if end == idx && col == 0 {
        let (step_end, ch_w) = next_display_cell(text, idx);
        return (step_end, step_end, ch_w);
    }
    (end, end, at)
}

fn slice_display_width(slice: &[u8]) -> u32 {
    let mut pos = 0usize;
    let mut total = 0u32;
    while pos < slice.len() {
        let (next, w) = next_display_cell(slice, pos);
        total = total.saturating_add(w);
        pos = next;
    }
    total
}

fn populate_customize_key_preview(
    env: TreeExpandEnv<'_, '_>,
    table: &[u8],
    key: KeyCode,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let Some(binding) = env.stores.keys.binding(table, key) else {
        return Ok(());
    };
    out.value_scratch.clear();
    let note = binding.note.unwrap_or(b"There is no note for this key.");
    out.value_scratch.extend_from_slice(note);
    if !note.is_empty() && !note.ends_with(b".") {
        out.value_scratch.push(b'.');
    }
    out.customize_scratch.clear();
    out.customize_scratch
        .extend_from_slice(b"This key is in the ");
    out.customize_scratch.extend_from_slice(table);
    out.customize_scratch.extend_from_slice(b" table.");
    let mut w = CustomizeWriter::new(env, inner, palette, out);
    w.out.expand_scratch.clear();
    w.out.expand_scratch.extend_from_slice(&w.out.value_scratch);
    let ok = write_scratch_text(&mut w)?;
    if !ok || !w.skip_line(SkipTail::RequireTwoRows)? {
        return Ok(());
    }
    w.out.expand_scratch.clear();
    w.out
        .expand_scratch
        .extend_from_slice(&w.out.customize_scratch);
    if !write_scratch_text(&mut w)? {
        return Ok(());
    }
    let rep = if binding.repeat == multiplexer_state::keys::Repeat::Yes {
        b"on".as_slice()
    } else {
        b"off".as_slice()
    };
    if !w.write_value(b"Repeat: ", rep)? || !w.skip_line(SkipTail::RequireTwoRows)? {
        return Ok(());
    }
    w.out.value_scratch.clear();
    write_binding_command_into(binding, &mut w.out.value_scratch);
    if !write_value_from_value_scratch(&mut w, b"Command: ")? {
        return Ok(());
    }
    if let Some(def_bd) = env.stores.keys.default_binding(table, key) {
        w.out.customize_scratch.clear();
        write_binding_command_into(def_bd, &mut w.out.customize_scratch);
        if w.out.customize_scratch != w.out.value_scratch {
            w.out.value_scratch.clear();
            w.out
                .value_scratch
                .extend_from_slice(&w.out.customize_scratch);
            let _ = write_value_from_value_scratch(&mut w, b"The default is: ")?;
        }
    }
    Ok(())
}

pub(crate) fn write_binding_command_into(
    binding: multiplexer_state::keys::BindingView<'_>,
    out: &mut Vec<u8>,
) {
    if binding.commands.is_empty() {
        multiplexer_state::keys::unescape_top_level_semicolons_into(binding.command, out);
    } else {
        multiplexer_lang::print_list_into(binding.commands, out);
    }
}

fn write_scratch_text(w: &mut CustomizeWriter<'_, '_, '_>) -> Result<bool, ClientViewError> {
    let text = std::mem::take(&mut w.out.expand_scratch);
    let result = w.write_text(&text, b"", AfterText::EndLine);
    w.out.expand_scratch = text;
    result
}

fn write_value_from_value_scratch(
    w: &mut CustomizeWriter<'_, '_, '_>,
    label: &[u8],
) -> Result<bool, ClientViewError> {
    let value = std::mem::take(&mut w.out.value_scratch);
    let result = w.write_value(label, &value);
    w.out.value_scratch = value;
    result
}

fn populate_customize_env_preview(
    env: TreeExpandEnv<'_, '_>,
    state: &TreeModeState,
    name: &[u8],
    scope: CustomizeScope,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let is_global = scope == CustomizeScope::GlobalEnvironment;
    let env_store = if is_global {
        env.stores.environment.global()
    } else {
        let Some(sid) = state.source_fs.session else {
            return Ok(());
        };
        let Some(se) = env.stores.environment.session(SessionKey::new(sid.raw())) else {
            return Ok(());
        };
        se
    };
    let Some(entry) = env_store.find(name) else {
        return Ok(());
    };
    let mut w = CustomizeWriter::new(env, inner, palette, out);
    let intro = if is_global {
        b"This is a global environment variable.".as_slice()
    } else {
        b"This is a session environment variable.".as_slice()
    };
    if !w.write_text(intro, b"", AfterText::EndLine)? {
        return Ok(());
    }
    if entry.visibility == Visibility::Hidden
        && !w.write_text(b"This variable is hidden.", b"", AfterText::EndLine)?
    {
        return Ok(());
    }
    if !w.skip_line(SkipTail::RequireTwoRows)? {
        return Ok(());
    }
    let ok = match entry.value {
        None => w.write_text(b"Variable is removed.", b"", AfterText::EndLine)?,
        Some(val) => w.write_value(b"Variable value: ", val)?,
    };
    if !ok || is_global {
        return Ok(());
    }
    if let Some(parent) = env.stores.environment.global().find(name) {
        let _ = match parent.value {
            None => w.write_text(b"Global variable is removed.", b"", AfterText::EndLine)?,
            Some(val) => w.write_value(b"Global value: ", val)?,
        };
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "renders customize option preview lines into reusable TreeViewBuffer storage"
)]
fn populate_customize_option_preview(
    env: TreeExpandEnv<'_, '_>,
    state: &TreeModeState,
    name: &[u8],
    array_key: Option<&[u8]>,
    scope: CustomizeScope,
    inner: Rect,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let stores = env.stores;
    let Some(node) = customize_option_node(state, scope) else {
        return Ok(());
    };
    let Some((owner, entry)) = stores.options.get(node, name) else {
        return Ok(());
    };
    let spec = entry.spec();
    let info = OptionHookInfo {
        is_hook: spec.is_some_and(|sp| sp.flags.is_hook()),
        is_user_hook: name.starts_with(b"@") && stores.options.is_user_hook_registered(name),
        is_array: spec.is_some_and(|sp| sp.flags.is_array()),
        monitor: stores.hooks.monitor_spec(owner, name),
    };
    let unit = spec.and_then(|sp| sp.unit);
    let mut w = CustomizeWriter::new(env, inner, palette, out);
    if !write_customize_option_header(&mut w, state, owner, name, spec, info, array_key)? {
        return Ok(());
    }
    if !w.skip_line(SkipTail::RequireTwoRows)? {
        return Ok(());
    }
    let val_label = if info.is_any_hook() {
        b"Hook command: ".as_slice()
    } else {
        b"Option value: ".as_slice()
    };
    w.out.value_scratch.clear();
    write_option_value_into(
        &stores.options,
        node,
        name,
        array_key,
        &mut w.out.value_scratch,
    );
    let raw_value_len = w.out.value_scratch.len();
    append_option_unit(unit, &mut w.out.value_scratch);
    if !write_value_from_value_scratch(&mut w, val_label)? {
        return Ok(());
    }
    w.out.value_scratch.truncate(raw_value_len);
    if info.is_any_hook() && !write_customize_hook_fire(&mut w, state, owner, name, info)? {
        return Ok(());
    }
    if !write_customize_option_extras(&mut w, state, node, name, array_key, spec, unit)? {
        return Ok(());
    }
    write_customize_option_parents(&mut w, state, owner, name, scope, info.is_array, unit)
}

fn customize_option_node(state: &TreeModeState, scope: CustomizeScope) -> Option<OptNode> {
    match scope {
        CustomizeScope::Server => Some(OptNode::Server),
        CustomizeScope::GlobalSession => Some(OptNode::GlobalSession),
        CustomizeScope::Session => {
            Some(state.source_fs.session.map_or(OptNode::GlobalSession, |s| {
                OptNode::Session(OptSessionId(s.raw()))
            }))
        }
        CustomizeScope::GlobalWindow => Some(OptNode::GlobalWindow),
        CustomizeScope::Window => Some(state.source_fs.window.map_or(OptNode::GlobalWindow, |w| {
            OptNode::Window(OptWindowId(w.raw()))
        })),
        CustomizeScope::Pane => Some(
            state
                .source_fs
                .pane
                .map_or(OptNode::GlobalWindow, |p| OptNode::Pane(OptPaneId(p.raw()))),
        ),
        CustomizeScope::GlobalEnvironment | CustomizeScope::SessionEnvironment => None,
    }
}

fn write_customize_option_header(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    owner: OptNode,
    name: &[u8],
    spec: Option<&'static OptionSpec>,
    info: OptionHookInfo<'_>,
    array_key: Option<&[u8]>,
) -> Result<bool, ClientViewError> {
    let desc = spec.and_then(|sp| sp.text).unwrap_or(if info.is_monitor() {
        b"This hook runs when a monitor changes."
    } else if info.is_user_hook {
        b"This hook doesn't have a description."
    } else {
        b"This option doesn't have a description."
    });
    if !w.write_text(desc, b"", AfterText::EndLine)? || !w.skip_line(SkipTail::RequireTwoRows)? {
        return Ok(false);
    }
    let scope_desc = option_scope_sentence(spec, info);
    if !w.write_text(scope_desc, b"", AfterText::EndLine)? {
        return Ok(false);
    }
    if let Some(monitor_spec) = info.monitor {
        let monitor_text = monitor_spec.to_option_value();
        if !w.write_value(b"Monitor: ", &monitor_text)? {
            return Ok(false);
        }
    }
    if info.is_array {
        if info.is_hook {
            if array_key.is_none() {
                if !w.write_text(b"This is an array hook.", b"", AfterText::EndLine)? {
                    return Ok(false);
                }
                let _ = write_customize_hook_fire(w, state, owner, name, info)?;
                return Ok(false);
            }
        } else if let Some(key) = array_key {
            w.out.expand_scratch.clear();
            w.out
                .expand_scratch
                .extend_from_slice(b"This is an array option, key ");
            w.out.expand_scratch.extend_from_slice(key);
            w.out.expand_scratch.push(b'.');
            if !write_scratch_text(w)? {
                return Ok(false);
            }
        } else {
            let _ = w.write_text(b"This is an array option.", b"", AfterText::EndLine)?;
            return Ok(false);
        }
    }
    Ok(true)
}

fn write_customize_hook_fire(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    owner: OptNode,
    name: &[u8],
    info: OptionHookInfo<'_>,
) -> Result<bool, ClientViewError> {
    let record = if info.is_monitor() {
        w.env
            .stores
            .hooks
            .monitor_record(owner, name)
            .unwrap_or_default()
    } else {
        w.env.stores.hooks.fire_record(owner, name)
    };
    let fire_secs = record.last_time_ms.div_euclid(1_000);
    let mut count_buf = [0u8; 24];
    let count_bytes = fmt_u64_stack(record.fires, &mut count_buf);
    if fire_secs != 0 {
        let mut secs_buf = [0u8; 24];
        let secs_bytes = fmt_i64_stack(i64::try_from(fire_secs).unwrap_or(i64::MAX), &mut secs_buf);
        let target = FormatTarget::from_find_state(&w.env.stores.state, &state.source_fs, None);
        let locals = [(b"hook_fire_time".as_slice(), secs_bytes)];
        expand_into_scratch_with_jobs(
            w.env.stores,
            w.env.now_ms,
            b"#{t/p:hook_fire_time}",
            target,
            &locals,
            w.env.facts,
            NO_JOBS_FLAGS,
            ExpandJobSpec::new(w.env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
            &mut w.out.customize_scratch,
        )?;
        w.out.expand_scratch.clear();
        w.out
            .expand_scratch
            .extend_from_slice(b"This hook has been fired ");
        w.out.expand_scratch.extend_from_slice(count_bytes);
        w.out.expand_scratch.extend_from_slice(b" times, last ");
        w.out
            .expand_scratch
            .extend_from_slice(&w.out.customize_scratch);
        w.out.expand_scratch.push(b'.');
        return write_scratch_text(w);
    }
    w.out.expand_scratch.clear();
    w.out
        .expand_scratch
        .extend_from_slice(b"This hook has been fired ");
    w.out.expand_scratch.extend_from_slice(count_bytes);
    w.out.expand_scratch.extend_from_slice(b" times.");
    write_scratch_text(w)
}

fn option_scope_sentence(
    spec: Option<&'static OptionSpec>,
    info: OptionHookInfo<'_>,
) -> &'static [u8] {
    if info.is_monitor() {
        return b"This is a monitor hook.";
    }
    if info.is_user_hook {
        return b"This is a user hook.";
    }
    let Some(sp) = spec else {
        return b"This is a user option.";
    };
    let is_win = sp.scopes.is_window();
    let is_pane = sp.scopes.is_pane();
    if info.is_hook {
        if is_win && is_pane {
            b"This is a window and pane hook."
        } else if is_win {
            b"This is a window hook."
        } else if sp.scopes.is_session() {
            b"This is a session hook."
        } else {
            b"This is a server hook."
        }
    } else if is_win && is_pane {
        b"This is a window and pane option."
    } else if is_win {
        b"This is a window option."
    } else if sp.scopes.is_session() {
        b"This is a session option."
    } else {
        b"This is a server option."
    }
}

fn write_customize_option_extras(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    node: OptNode,
    name: &[u8],
    array_key: Option<&[u8]>,
    spec: Option<&'static OptionSpec>,
    unit: Option<&[u8]>,
) -> Result<bool, ClientViewError> {
    if spec.is_none_or(|sp| sp.option_type == OptionType::String)
        && !write_customize_option_expanded(w, state)?
    {
        return Ok(false);
    }
    let Some(sp) = spec else {
        return Ok(true);
    };
    if sp.option_type == OptionType::Choice
        && !sp.choices.is_empty()
        && !write_customize_option_choices(w, sp.choices)?
    {
        return Ok(false);
    }
    if !write_customize_option_sample(w, state, node, name, sp)? {
        return Ok(false);
    }
    if array_key.is_none() {
        w.out.customize_scratch.clear();
        write_option_default_into(sp, &mut w.out.customize_scratch);
        if w.out.customize_scratch != w.out.value_scratch {
            w.out.value_scratch.clear();
            w.out
                .value_scratch
                .extend_from_slice(&w.out.customize_scratch);
            append_option_unit(unit, &mut w.out.value_scratch);
            return write_value_from_value_scratch(w, b"The default is: ");
        }
    }
    Ok(true)
}

fn write_customize_option_expanded(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
) -> Result<bool, ClientViewError> {
    let target = FormatTarget::from_find_state(&w.env.stores.state, &state.source_fs, None);
    w.out.customize_scratch.clear();
    w.out
        .customize_scratch
        .extend_from_slice(&w.out.value_scratch);
    expand_into_scratch_with_jobs(
        w.env.stores,
        w.env.now_ms,
        &w.out.customize_scratch,
        target,
        &[],
        w.env.facts,
        Flags::PLAIN,
        ExpandJobSpec::new(w.env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
        &mut w.out.expand_scratch,
    )?;
    if w.out.expand_scratch == w.out.customize_scratch {
        return Ok(true);
    }
    w.out.value_scratch.clear();
    w.out.value_scratch.extend_from_slice(&w.out.expand_scratch);
    let ok = write_value_from_value_scratch(w, b"This expands to: ")?;
    w.out.value_scratch.clear();
    w.out
        .value_scratch
        .extend_from_slice(&w.out.customize_scratch);
    Ok(ok)
}

fn write_customize_option_choices(
    w: &mut CustomizeWriter<'_, '_, '_>,
    choices: &'static [&'static [u8]],
) -> Result<bool, ClientViewError> {
    w.out.customize_scratch.clear();
    for (idx, choice) in choices.iter().enumerate() {
        if idx > 0 {
            w.out.customize_scratch.extend_from_slice(b", ");
        }
        w.out.customize_scratch.extend_from_slice(choice);
    }
    w.out.expand_scratch.clear();
    w.out.expand_scratch.extend_from_slice(&w.out.value_scratch);
    w.out.value_scratch.clear();
    w.out
        .value_scratch
        .extend_from_slice(&w.out.customize_scratch);
    let ok = write_value_from_value_scratch(w, b"Available values are: ")?;
    w.out.value_scratch.clear();
    w.out.value_scratch.extend_from_slice(&w.out.expand_scratch);
    Ok(ok)
}

fn write_customize_option_sample(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    node: OptNode,
    name: &[u8],
    sp: &'static OptionSpec,
) -> Result<bool, ClientViewError> {
    if sp.option_type == OptionType::Colour {
        if !w.write_text(b"This is a colour option: ", b"", AfterText::StayOnLine)? {
            return Ok(false);
        }
        w.out.customize_scratch.clear();
        w.out.customize_scratch.extend_from_slice(b"#[fg=");
        write_option_value_into(
            &w.env.stores.options,
            node,
            name,
            None,
            &mut w.out.customize_scratch,
        );
        w.out.customize_scratch.push(b']');
        return write_customize_example_with_scratch_style(w);
    }
    if sp.flags.is_colour() {
        if !w.write_text(b"This is a colour option: ", b"", AfterText::StayOnLine)? {
            return Ok(false);
        }
        build_colour_option_style_prefix(w, state, node, name)?;
        return write_customize_example_with_scratch_style(w);
    }
    if sp.flags.is_style() {
        if !w.write_text(b"This is a style option: ", b"", AfterText::StayOnLine)? {
            return Ok(false);
        }
        build_style_option_style_prefix(w, state, node, name)?;
        return write_customize_example_with_scratch_style(w);
    }
    Ok(true)
}

fn write_customize_example_with_scratch_style(
    w: &mut CustomizeWriter<'_, '_, '_>,
) -> Result<bool, ClientViewError> {
    let style_prefix = std::mem::take(&mut w.out.customize_scratch);
    let result = w.write_text(b"EXAMPLE", &style_prefix, AfterText::EndLine);
    w.out.customize_scratch = style_prefix;
    result
}

fn build_colour_option_style_prefix(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    node: OptNode,
    name: &[u8],
) -> Result<(), ClientViewError> {
    expand_option_string_into_scratch(w, state, node, name)?;
    w.out.customize_scratch.clear();
    if w.out.expand_scratch.is_empty() {
        if !w
            .out
            .customize_fixes
            .contains(&DIFF_CUSTOMIZE_EMPTY_COLOUR_SAMPLE)
        {
            w.out
                .customize_fixes
                .push(DIFF_CUSTOMIZE_EMPTY_COLOUR_SAMPLE);
        }
        return Ok(());
    }
    if let Some(colour) = Colour::parse(&w.out.expand_scratch)
        && colour != Colour::DEFAULT
    {
        w.out.customize_scratch.extend_from_slice(b"#[fg=");
        colour.write_into(&mut w.out.customize_scratch);
        w.out.customize_scratch.push(b']');
    }
    Ok(())
}

fn build_style_option_style_prefix(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    node: OptNode,
    name: &[u8],
) -> Result<(), ClientViewError> {
    expand_option_string_into_scratch(w, state, node, name)?;
    w.out.customize_scratch.clear();
    let style = &w.out.expand_scratch;
    if !style.is_empty()
        && let Ok(parsed) = parse_style(CellStyle::DEFAULT, style)
    {
        write_cell_style_prefix(parsed.cell, &mut w.out.customize_scratch);
    }
    Ok(())
}

fn write_cell_style_prefix(cell: CellStyle, dst: &mut Vec<u8>) {
    if cell == CellStyle::DEFAULT {
        return;
    }
    dst.extend_from_slice(b"#[");
    let mut need_comma = false;
    let push_sep = |dst: &mut Vec<u8>, need_comma: &mut bool| {
        if *need_comma {
            dst.push(b',');
        } else {
            *need_comma = true;
        }
    };
    if cell.fg != Colour::DEFAULT {
        push_sep(dst, &mut need_comma);
        dst.extend_from_slice(b"fg=");
        cell.fg.write_into(dst);
    }
    if cell.bg != Colour::DEFAULT {
        push_sep(dst, &mut need_comma);
        dst.extend_from_slice(b"bg=");
        cell.bg.write_into(dst);
    }
    if cell.us != Colour::DEFAULT {
        push_sep(dst, &mut need_comma);
        dst.extend_from_slice(b"us=");
        cell.us.write_into(dst);
    }
    for &(flag, name) in &CELL_ATTR_NAMES {
        if cell.attrs.contains(flag) {
            push_sep(dst, &mut need_comma);
            dst.extend_from_slice(name);
        }
    }
    dst.push(b']');
}

fn expand_option_string_into_scratch(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    node: OptNode,
    name: &[u8],
) -> Result<(), ClientViewError> {
    let stores = w.env.stores;
    let raw = read_string(&stores.options, node, name).unwrap_or(b"");
    if raw.windows(2).any(|pair| pair == b"#{") {
        let target = FormatTarget::from_find_state(&stores.state, &state.source_fs, None);
        return expand_into_scratch_with_jobs(
            stores,
            w.env.now_ms,
            raw,
            target,
            &[],
            w.env.facts,
            Flags::PLAIN,
            ExpandJobSpec::new(w.env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
            &mut w.out.expand_scratch,
        );
    }
    w.out.expand_scratch.clear();
    w.out.expand_scratch.extend_from_slice(raw);
    Ok(())
}

fn write_customize_option_parents(
    w: &mut CustomizeWriter<'_, '_, '_>,
    state: &TreeModeState,
    owner: OptNode,
    name: &[u8],
    scope: CustomizeScope,
    is_array: bool,
    unit: Option<&[u8]>,
) -> Result<(), ClientViewError> {
    if is_array || !w.skip_line(SkipTail::AllowLastRow)? {
        return Ok(());
    }
    let (win_parent, global_parent) = match scope {
        CustomizeScope::Pane => (
            state
                .source_fs
                .window
                .map(|wid| OptNode::Window(OptWindowId(wid.raw()))),
            Some(OptNode::GlobalWindow),
        ),
        CustomizeScope::Window => (None, Some(OptNode::GlobalWindow)),
        CustomizeScope::Session => (None, Some(OptNode::GlobalSession)),
        _ => (None, None),
    };
    if let Some(wp) = win_parent
        && owner != wp
        && w.env.stores.options.get_only(wp, name).is_some()
    {
        w.out.value_scratch.clear();
        write_option_value_into(
            &w.env.stores.options,
            wp,
            name,
            None,
            &mut w.out.value_scratch,
        );
        append_option_unit(unit, &mut w.out.value_scratch);
        let mut label_buf = [0u8; 64];
        let win_idx = u32::try_from(state.source_fs.index).unwrap_or(0);
        let mut idx_buf = [0u8; 16];
        let idx_bytes = fmt_u32_stack(win_idx, &mut idx_buf);
        let prefix = b"Window value (from window ";
        let suffix = b"): ";
        let total = prefix.len() + idx_bytes.len() + suffix.len();
        label_buf[..prefix.len()].copy_from_slice(prefix);
        label_buf[prefix.len()..prefix.len() + idx_bytes.len()].copy_from_slice(idx_bytes);
        label_buf[prefix.len() + idx_bytes.len()..total].copy_from_slice(suffix);
        if !write_value_from_value_scratch(w, &label_buf[..total])? {
            return Ok(());
        }
    }
    if let Some(gp) = global_parent
        && owner != gp
        && w.env.stores.options.get_only(gp, name).is_some()
    {
        w.out.value_scratch.clear();
        write_option_value_into(
            &w.env.stores.options,
            gp,
            name,
            None,
            &mut w.out.value_scratch,
        );
        append_option_unit(unit, &mut w.out.value_scratch);
        let _ = write_value_from_value_scratch(w, b"Global value: ")?;
    }
    Ok(())
}

fn append_option_unit(unit: Option<&[u8]>, dst: &mut Vec<u8>) {
    if let Some(u) = unit {
        dst.push(b' ');
        dst.extend_from_slice(u);
    }
}

fn write_option_default_into(sp: &'static OptionSpec, dst: &mut Vec<u8>) {
    match sp.option_type {
        OptionType::String | OptionType::Command => {
            if let Some(s) = sp.default_str {
                dst.extend_from_slice(s);
            }
        }
        OptionType::Number => {
            let mut buf = [0u8; 24];
            dst.extend_from_slice(fmt_i64_stack(sp.default_num.cast_signed(), &mut buf));
        }
        OptionType::Flag => {
            dst.extend_from_slice(if sp.default_num != 0 { b"on" } else { b"off" });
        }
        OptionType::Choice => {
            if let Some(choice) = sp.choices.get(usize::try_from(sp.default_num).unwrap_or(0)) {
                dst.extend_from_slice(choice);
            }
        }
        OptionType::Colour => {
            let raw = i32::try_from(sp.default_num.cast_signed()).unwrap_or(8);
            Colour::from_raw(raw).write_into(dst);
        }
        OptionType::Key => {
            let _ = KeyCode::from_raw(sp.default_num).format_into(dst);
        }
    }
}

fn write_option_value_into(
    options: &OptionStore,
    node: OptNode,
    name: &[u8],
    array_key: Option<&[u8]>,
    dst: &mut Vec<u8>,
) {
    let Some((_, entry)) = options.get(node, name) else {
        return;
    };
    let scalar = match (&entry.value, array_key) {
        (OptionValue::Scalar(s), None) => Some(s),
        (OptionValue::Array(_), Some(key_bytes)) => {
            parse_array_key_ref(key_bytes).and_then(|key| entry.array_get_ref(key))
        }
        _ => None,
    };
    let Some(val) = scalar else {
        return;
    };
    let spec = entry.spec();
    match val {
        ScalarValue::String(bytes) => dst.extend_from_slice(bytes),
        ScalarValue::Number(n) => {
            let mut buf = [0u8; 24];
            dst.extend_from_slice(fmt_i64_stack(*n, &mut buf));
        }
        ScalarValue::Flag(flag) => dst.extend_from_slice(if *flag { b"on" } else { b"off" }),
        ScalarValue::Choice(idx) => {
            if let Some(choice) = spec.and_then(|sp| sp.choices.get(*idx as usize)) {
                dst.extend_from_slice(choice);
            } else {
                let mut buf = [0u8; 16];
                dst.extend_from_slice(fmt_u32_stack(*idx, &mut buf));
            }
        }
        ScalarValue::Colour(c) => c.write_into(dst),
        ScalarValue::Key(k) => {
            let _ = k.format_into(dst);
        }
        ScalarValue::Command(cmds) => {
            for (idx, cmd) in cmds.iter().enumerate() {
                if idx > 0 {
                    dst.extend_from_slice(b" ; ");
                }
                dst.extend_from_slice(&multiplexer_lang::print_command(cmd));
            }
        }
    }
}

fn populate_tree_help(
    env: TreeExpandEnv<'_, '_>,
    mode: PaneModeKind,
    target: FormatTarget<'_>,
    draw_w: u32,
    draw_h: u32,
    palette: &mut ThemePalette,
    out: &mut TreeViewBuffer,
) -> Result<(), ClientViewError> {
    let (extra_w, item_word, mid_lines): (u32, &[u8], &[&[u8]]) = match mode {
        PaneModeKind::Tree => (51, b"item", &WINDOW_TREE_HELP_LINES),
        PaneModeKind::Buffer => (0, b"buffer", &WINDOW_BUFFER_HELP_LINES),
        PaneModeKind::Client => (0, b"client", &WINDOW_CLIENT_HELP_LINES),
        PaneModeKind::Customize => (52, b"item", &WINDOW_CUSTOMIZE_HELP_LINES),
        _ => (0, b"item", &[]),
    };
    let w = extra_w.max(TREE_HELP_DEFAULT_WIDTH);
    let total_h =
        u32::try_from(TREE_HELP_START.len() + mid_lines.len() + TREE_HELP_END.len()).unwrap_or(0);
    let box_w = w.saturating_add(2);
    let box_h = total_h.saturating_add(2);
    if draw_w < box_w || draw_h < box_h {
        return Ok(());
    }
    out.help_box = Rect {
        x: (draw_w - box_w) / 2,
        y: (draw_h - box_h) / 2,
        width: box_w,
        height: box_h,
    };
    for group in [&TREE_HELP_START[..], mid_lines, &TREE_HELP_END[..]] {
        for &raw_tpl in group {
            substitute_percent1_into(raw_tpl, item_word, &mut out.line_scratch);
            expand_into_scratch_with_jobs(
                env.stores,
                env.now_ms,
                &out.line_scratch,
                target,
                &[],
                env.facts,
                Flags::PLAIN,
                ExpandJobSpec::new(env.job_mode, ExpandJobClient::Global, ExpandJobTag::None),
                &mut out.expand_scratch,
            )?;
            let slot = out.help_line_count;
            if slot == out.help_lines.len() {
                out.help_lines.push(StatusDrawBuffer::new());
            }
            let inp = StatusDrawInput {
                expanded: &out.expand_scratch,
                width: w,
                base_style: CellStyle::DEFAULT,
                colour_mode: ColourMode::Normal,
            };
            draw_status_line(&inp, &mut out.help_lines[slot])?;
            palette.resolve_draw(
                env.stores,
                env.now_ms,
                &mut out.help_lines[slot],
                &mut out.theme_scratch,
            )?;
            out.help_line_count = slot + 1;
        }
    }
    Ok(())
}

fn substitute_percent1_into(tpl: &[u8], item: &[u8], dst: &mut Vec<u8>) {
    dst.clear();
    let mut i = 0usize;
    while i < tpl.len() {
        if tpl[i] == b'%' && tpl.get(i + 1) == Some(&b'1') {
            dst.extend_from_slice(item);
            i += 2;
        } else {
            dst.push(tpl[i]);
            i += 1;
        }
    }
}

fn resolve_tree_item_targets(
    stores: &Stores,
    item: &TreeItem,
) -> (
    Option<SessionId>,
    Option<u32>,
    Option<WindowId>,
    Option<PaneId>,
) {
    match item {
        TreeItem::Session { session_id, .. } => {
            let sid = SessionId::new(*session_id);
            let (win_idx, wid) = resolve_client_window(&stores.state, Some(sid));
            let pid = wid
                .and_then(|w| stores.state.window(w))
                .map(|w| w.active_pane);
            (Some(sid), win_idx, wid, pid)
        }
        TreeItem::Window {
            session_id,
            window_index,
            ..
        } => {
            let sid = SessionId::new(*session_id);
            let wid = stores
                .state
                .window_link(sid, *window_index)
                .map(|l| l.window);
            let pid = wid
                .and_then(|w| stores.state.window(w))
                .map(|w| w.active_pane);
            (Some(sid), Some(*window_index), wid, pid)
        }
        TreeItem::Pane {
            session_id,
            window_index,
            pane_id,
            ..
        } => {
            let sid = SessionId::new(*session_id);
            let wid = stores
                .state
                .window_link(sid, *window_index)
                .map(|l| l.window);
            (
                Some(sid),
                Some(*window_index),
                wid,
                Some(PaneId::new(*pane_id)),
            )
        }
    }
}

fn session_node_for_window(stores: &Stores, window: WindowId) -> OptNode {
    for meta in &stores.clients {
        if let Some(sid) = stores.state.client(meta.id).and_then(|c| c.session)
            && let Some(sess) = stores.state.session(sid)
            && stores
                .state
                .window_link(sid, sess.current_window_index)
                .is_some_and(|l| l.window == window)
        {
            return OptNode::Session(OptSessionId(sid.raw()));
        }
    }
    if let Some(link) = stores.state.first_window_link(window) {
        return OptNode::Session(OptSessionId(link.session.raw()));
    }
    OptNode::GlobalSession
}

fn pane_format_target(stores: &Stores, pane: PaneId, window: WindowId) -> FormatTarget<'static> {
    for meta in &stores.clients {
        if let Some(sid) = stores.state.client(meta.id).and_then(|c| c.session)
            && let Some(sess) = stores.state.session(sid)
            && let Some(link) = stores.state.window_link(sid, sess.current_window_index)
            && link.window == window
        {
            return FormatTarget {
                client: Some(meta.id),
                session: Some(sid),
                window_index: Some(link.index),
                window: Some(window),
                pane: Some(pane),
                ..FormatTarget::empty()
            };
        }
    }
    if let Some(link) = stores.state.first_window_link(window) {
        return FormatTarget {
            session: Some(link.session),
            window_index: Some(link.index),
            window: Some(window),
            pane: Some(pane),
            ..FormatTarget::empty()
        };
    }
    FormatTarget {
        window: Some(window),
        pane: Some(pane),
        ..FormatTarget::empty()
    }
}

const fn to_layout_rect(rect: multiplexer_modes::tree::Rect) -> Rect {
    Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

const fn bool_digit(value: bool) -> &'static [u8] {
    if value { b"1" } else { b"0" }
}

fn fmt_u64_stack(mut value: u64, buf: &mut [u8; 24]) -> &[u8] {
    if value == 0 {
        buf[23] = b'0';
        return &buf[23..];
    }
    let mut pos = 24usize;
    while value > 0 && pos > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
    }
    &buf[pos..]
}

fn fmt_u32_stack(mut value: u32, buf: &mut [u8; 16]) -> &[u8] {
    if value == 0 {
        buf[15] = b'0';
        return &buf[15..];
    }
    let mut pos = 16usize;
    while value > 0 && pos > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
    }
    &buf[pos..]
}

fn fmt_i64_stack(value: i64, buf: &mut [u8; 24]) -> &[u8] {
    if value == 0 {
        buf[23] = b'0';
        return &buf[23..];
    }
    let neg = value < 0;
    let mut abs = value.unsigned_abs();
    let mut pos = 24usize;
    while abs > 0 && pos > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(abs % 10).unwrap_or(0);
        abs /= 10;
    }
    if neg && pos > 0 {
        pos -= 1;
        buf[pos] = b'-';
    }
    &buf[pos..]
}
