use multiplexer_format::PaneFact as FormatPaneFact;
use multiplexer_options::{
    Node, OptionValue, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
    WindowId as OptWindowId,
};
use multiplexer_state::{
    PaneDetail, PaneFlags, PaneId, PaneRect, WindowId, WindowSnapshot,
    keys::{BracketedPasteMode, CursorKeyMode, ExtendedKeysMode, KeypadMode},
};
use multiplexer_text::{colour::Colour, push_display, vis};
use multiplexer_view::{CellStyle, parse_style};

use crate::{
    io::{AlternateScreen, CursorShape, PaneExitStatus},
    names,
    stores::PaneMeta,
};

use super::{FormatKind, FormatVariable, VariableView};

const DEFAULT_SHELL: &[u8] = b"/bin/sh";
const DEFAULT_HISTORY_LIMIT: u32 = 2_000;
const PANE_STATUS_OFF: u32 = 0;
const PANE_STATUS_TOP: u32 = 1;
const PANE_STATUS_BOTTOM: u32 = 2;
const PANE_STATUS_TOP_FLOATING: u32 = 3;
const PANE_STATUS_BOTTOM_FLOATING: u32 = 4;
const PANE_LINES_NONE: u32 = 6;

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"alternate_on",
        eval: alternate_on,
    },
    FormatVariable {
        name: b"alternate_saved_x",
        eval: alternate_saved_x,
    },
    FormatVariable {
        name: b"alternate_saved_y",
        eval: alternate_saved_y,
    },
    FormatVariable {
        name: b"bracket_paste_flag",
        eval: bracket_paste_flag,
    },
    FormatVariable {
        name: b"cursor_blinking",
        eval: cursor_blinking,
    },
    FormatVariable {
        name: b"cursor_character",
        eval: cursor_character,
    },
    FormatVariable {
        name: b"cursor_colour",
        eval: cursor_colour,
    },
    FormatVariable {
        name: b"cursor_flag",
        eval: cursor_flag,
    },
    FormatVariable {
        name: b"cursor_shape",
        eval: cursor_shape,
    },
    FormatVariable {
        name: b"cursor_very_visible",
        eval: cursor_very_visible,
    },
    FormatVariable {
        name: b"cursor_x",
        eval: cursor_x,
    },
    FormatVariable {
        name: b"cursor_y",
        eval: cursor_y,
    },
    FormatVariable {
        name: b"history_added",
        eval: history_added,
    },
    FormatVariable {
        name: b"history_all_bytes",
        eval: history_all_bytes,
    },
    FormatVariable {
        name: b"history_bytes",
        eval: history_bytes,
    },
    FormatVariable {
        name: b"history_collected",
        eval: history_collected,
    },
    FormatVariable {
        name: b"history_generation",
        eval: history_generation,
    },
    FormatVariable {
        name: b"history_limit",
        eval: history_limit,
    },
    FormatVariable {
        name: b"history_size",
        eval: history_size,
    },
    FormatVariable {
        name: b"insert_flag",
        eval: insert_flag,
    },
    FormatVariable {
        name: b"keypad_cursor_flag",
        eval: keypad_cursor_flag,
    },
    FormatVariable {
        name: b"keypad_flag",
        eval: keypad_flag,
    },
    FormatVariable {
        name: b"mouse_all_flag",
        eval: mouse_all_flag,
    },
    FormatVariable {
        name: b"mouse_any_flag",
        eval: mouse_any_flag,
    },
    FormatVariable {
        name: b"mouse_button_flag",
        eval: mouse_button_flag,
    },
    FormatVariable {
        name: b"mouse_sgr_flag",
        eval: mouse_sgr_flag,
    },
    FormatVariable {
        name: b"mouse_standard_flag",
        eval: mouse_standard_flag,
    },
    FormatVariable {
        name: b"mouse_utf8_flag",
        eval: mouse_utf8_flag,
    },
    FormatVariable {
        name: b"origin_flag",
        eval: origin_flag,
    },
    FormatVariable {
        name: b"pane_active",
        eval: pane_active,
    },
    FormatVariable {
        name: b"pane_at_bottom",
        eval: pane_at_bottom,
    },
    FormatVariable {
        name: b"pane_at_left",
        eval: pane_at_left,
    },
    FormatVariable {
        name: b"pane_at_right",
        eval: pane_at_right,
    },
    FormatVariable {
        name: b"pane_at_top",
        eval: pane_at_top,
    },
    FormatVariable {
        name: b"pane_bg",
        eval: pane_bg,
    },
    FormatVariable {
        name: b"pane_bottom",
        eval: pane_bottom,
    },
    FormatVariable {
        name: b"pane_command_duration",
        eval: pane_command_duration,
    },
    FormatVariable {
        name: b"pane_command_end_time",
        eval: pane_command_end_time,
    },
    FormatVariable {
        name: b"pane_command_running",
        eval: pane_command_running,
    },
    FormatVariable {
        name: b"pane_command_start_time",
        eval: pane_command_start_time,
    },
    FormatVariable {
        name: b"pane_command_status",
        eval: pane_command_status,
    },
    FormatVariable {
        name: b"pane_current_command",
        eval: pane_current_command,
    },
    FormatVariable {
        name: b"pane_current_path",
        eval: pane_current_path,
    },
    FormatVariable {
        name: b"pane_dead",
        eval: pane_dead,
    },
    FormatVariable {
        name: b"pane_dead_signal",
        eval: pane_dead_signal,
    },
    FormatVariable {
        name: b"pane_dead_status",
        eval: pane_dead_status,
    },
    FormatVariable {
        name: b"pane_dead_time",
        eval: pane_dead_time,
    },
    FormatVariable {
        name: b"pane_fg",
        eval: pane_fg,
    },
    FormatVariable {
        name: b"pane_flags",
        eval: pane_flags,
    },
    FormatVariable {
        name: b"pane_floating_flag",
        eval: pane_floating_flag,
    },
    FormatVariable {
        name: b"pane_format",
        eval: pane_format,
    },
    FormatVariable {
        name: b"pane_height",
        eval: pane_height,
    },
    FormatVariable {
        name: b"pane_id",
        eval: pane_id,
    },
    FormatVariable {
        name: b"pane_in_mode",
        eval: pane_in_mode,
    },
    FormatVariable {
        name: b"pane_index",
        eval: pane_index,
    },
    FormatVariable {
        name: b"pane_input_off",
        eval: pane_input_off,
    },
    FormatVariable {
        name: b"pane_key_mode",
        eval: pane_key_mode,
    },
    FormatVariable {
        name: b"pane_last",
        eval: pane_last,
    },
    FormatVariable {
        name: b"pane_last_output_time",
        eval: pane_last_output_time,
    },
    FormatVariable {
        name: b"pane_last_prompt_time",
        eval: pane_last_prompt_time,
    },
    FormatVariable {
        name: b"pane_left",
        eval: pane_left,
    },
    FormatVariable {
        name: b"pane_marked",
        eval: pane_marked,
    },
    FormatVariable {
        name: b"pane_marked_set",
        eval: pane_marked_set,
    },
    FormatVariable {
        name: b"pane_modal_flag",
        eval: pane_modal_flag,
    },
    FormatVariable {
        name: b"pane_mode",
        eval: pane_mode,
    },
    FormatVariable {
        name: b"pane_output_generation",
        eval: pane_output_generation,
    },
    FormatVariable {
        name: b"pane_path",
        eval: pane_path,
    },
    FormatVariable {
        name: b"pane_pb_progress",
        eval: pane_pb_progress,
    },
    FormatVariable {
        name: b"pane_pb_state",
        eval: pane_pb_state,
    },
    FormatVariable {
        name: b"pane_pid",
        eval: pane_pid,
    },
    FormatVariable {
        name: b"pane_pipe",
        eval: pane_pipe,
    },
    FormatVariable {
        name: b"pane_pipe_pid",
        eval: pane_pipe_pid,
    },
    FormatVariable {
        name: b"pane_private_modes",
        eval: pane_private_modes,
    },
    FormatVariable {
        name: b"pane_right",
        eval: pane_right,
    },
    FormatVariable {
        name: b"pane_search_string",
        eval: pane_search_string,
    },
    FormatVariable {
        name: b"pane_start_command",
        eval: pane_start_command,
    },
    FormatVariable {
        name: b"pane_start_command_list",
        eval: pane_start_command_list,
    },
    FormatVariable {
        name: b"pane_start_path",
        eval: pane_start_path,
    },
    FormatVariable {
        name: b"pane_synchronized",
        eval: pane_synchronized,
    },
    FormatVariable {
        name: b"pane_tabs",
        eval: pane_tabs,
    },
    FormatVariable {
        name: b"pane_title",
        eval: pane_title,
    },
    FormatVariable {
        name: b"pane_top",
        eval: pane_top,
    },
    FormatVariable {
        name: b"pane_tty",
        eval: pane_tty,
    },
    FormatVariable {
        name: b"pane_unseen_changes",
        eval: pane_unseen_changes,
    },
    FormatVariable {
        name: b"pane_unzoomed_height",
        eval: pane_unzoomed_height,
    },
    FormatVariable {
        name: b"pane_unzoomed_width",
        eval: pane_unzoomed_width,
    },
    FormatVariable {
        name: b"pane_width",
        eval: pane_width,
    },
    FormatVariable {
        name: b"pane_x",
        eval: pane_x,
    },
    FormatVariable {
        name: b"pane_y",
        eval: pane_y,
    },
    FormatVariable {
        name: b"pane_z",
        eval: pane_z,
    },
    FormatVariable {
        name: b"pane_zoomed_flag",
        eval: pane_zoomed_flag,
    },
    FormatVariable {
        name: b"scroll_region_lower",
        eval: scroll_region_lower,
    },
    FormatVariable {
        name: b"scroll_region_upper",
        eval: scroll_region_upper,
    },
    FormatVariable {
        name: b"synchronized_output_flag",
        eval: synchronized_output_flag,
    },
    FormatVariable {
        name: b"wrap_flag",
        eval: wrap_flag,
    },
];

fn target_pane<'a>(view: &'a VariableView<'a>) -> Option<(WindowSnapshot<'a>, PaneDetail<'a>)> {
    let pid = view.target.pane?;
    let detail = view.state.pane_detail(pid)?;
    let window = view.state.window(detail.window)?;
    Some((window, detail))
}

fn find_pane_meta<'a>(view: &'a VariableView<'a>, id: PaneId) -> Option<&'a PaneMeta> {
    let idx = view.panes.binary_search_by_key(&id, |meta| meta.id).ok()?;
    Some(&view.panes[idx])
}

fn option_u32(view: &VariableView<'_>, node: Node, name: &[u8], default: u32) -> u32 {
    let Some((_, entry)) = view.options.get(node, name) else {
        return default;
    };
    match &entry.value {
        OptionValue::Scalar(ScalarValue::Number(value)) => u32::try_from(*value).unwrap_or(default),
        OptionValue::Scalar(ScalarValue::Choice(choice)) => *choice,
        OptionValue::Scalar(ScalarValue::Flag(flag)) => u32::from(*flag),
        OptionValue::Scalar(_) | OptionValue::Array(_) => default,
    }
}

fn option_bytes<'a>(view: &'a VariableView<'a>, node: Node, name: &[u8]) -> Option<&'a [u8]> {
    let (_, entry) = view.options.get(node, name)?;
    match &entry.value {
        OptionValue::Scalar(ScalarValue::String(bytes)) => Some(bytes.as_slice()),
        OptionValue::Scalar(_) | OptionValue::Array(_) => None,
    }
}

fn window_pane_status(view: &VariableView<'_>, wid: WindowId) -> u32 {
    let status = option_u32(
        view,
        Node::Window(OptWindowId(wid.raw())),
        b"pane-border-status",
        PANE_STATUS_OFF,
    );
    if status == PANE_STATUS_TOP_FLOATING || status == PANE_STATUS_BOTTOM_FLOATING {
        PANE_STATUS_OFF
    } else {
        status
    }
}

fn pane_edge_status(view: &VariableView<'_>, pane: &PaneDetail<'_>) -> u32 {
    if !pane.flags.contains(PaneFlags::FLOATING) {
        return window_pane_status(view, pane.window);
    }
    let pane_node = Node::Pane(OptPaneId(pane.id.raw()));
    if option_u32(view, pane_node, b"pane-border-lines", 0) == PANE_LINES_NONE {
        return PANE_STATUS_OFF;
    }
    let status = option_u32(view, pane_node, b"pane-border-status", PANE_STATUS_OFF);
    match status {
        PANE_STATUS_TOP_FLOATING => PANE_STATUS_TOP,
        PANE_STATUS_BOTTOM_FLOATING => PANE_STATUS_BOTTOM,
        other => other,
    }
}

pub(crate) fn pane_effective_rect(
    view: &VariableView<'_>,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    use_full: bool,
) -> PaneRect {
    crate::view::effective_pane_rect_from_parts(
        view.state,
        view.options,
        view.modes,
        find_pane_meta(view, pane.id),
        window,
        pane,
        use_full,
    )
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn alternate_on(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id)
        .is_some_and(|meta| meta.alternate_screen == AlternateScreen::Alternate);
    out.push(if on { b'1' } else { b'0' });
}

fn alternate_saved_x(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let x = find_pane_meta(view, pane.id).map_or(u32::MAX, |meta| meta.cursor.saved_x);
    push_display(out, x);
}

fn alternate_saved_y(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let y = find_pane_meta(view, pane.id).map_or(u32::MAX, |meta| meta.cursor.saved_y);
    push_display(out, y);
}

fn bracket_paste_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id)
        .is_some_and(|meta| meta.key_modes.bracketed_paste == BracketedPasteMode::Enabled);
    out.push(if on { b'1' } else { b'0' });
}

fn cursor_blinking(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let blinking = find_pane_meta(view, pane.id).is_some_and(|meta| meta.cursor.blinking);
    out.push(if blinking { b'1' } else { b'0' });
}

fn cursor_character(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(meta) = find_pane_meta(view, pane.id) {
        if let Some(bytes) = meta.cursor_character.as_deref() {
            view.mark_present();
            out.extend_from_slice(bytes);
        }
    } else {
        view.mark_present();
        out.push(b' ');
    }
}

fn cursor_colour(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let pane_colour = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.cursor.colour)
        .filter(|&c| c != Colour::NONE);
    let colour = pane_colour.unwrap_or_else(|| {
        let pane_node = Node::Pane(OptPaneId(pane.id.raw()));
        option_bytes(view, pane_node, b"cursor-colour")
            .filter(|raw| !raw.is_empty())
            .and_then(Colour::parse)
            .unwrap_or(Colour::NONE)
    });
    colour.write_into(out);
}

fn cursor_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let visible = find_pane_meta(view, pane.id).is_none_or(|meta| meta.cursor.visible);
    out.push(if visible { b'1' } else { b'0' });
}

fn cursor_shape(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let shape =
        find_pane_meta(view, pane.id).map_or(CursorShape::Default, |meta| meta.cursor.shape);
    out.extend_from_slice(shape.as_bytes());
}

fn cursor_very_visible(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let very = find_pane_meta(view, pane.id).is_some_and(|meta| meta.cursor.very_visible);
    out.push(if very { b'1' } else { b'0' });
}

fn cursor_x(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let x = find_pane_meta(view, pane.id).map_or(0, |meta| meta.cursor.x);
    push_display(out, x);
}

fn cursor_y(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let y = find_pane_meta(view, pane.id).map_or(0, |meta| meta.cursor.y);
    push_display(out, y);
}

fn history_added(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let added = find_pane_meta(view, pane.id).map_or(0, |meta| meta.history.added);
    push_display(out, added);
}

fn history_all_bytes(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, pane)) = target_pane(view) {
        view.query_fact(pane.id, FormatPaneFact::HistoryAllBytes, out);
    }
}

fn history_bytes(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let bytes = find_pane_meta(view, pane.id).map_or(0, |meta| meta.history.bytes);
    push_display(out, bytes);
}

fn history_collected(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let collected = find_pane_meta(view, pane.id).map_or(0, |meta| meta.history.collected);
    push_display(out, collected);
}

fn history_generation(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let generation = find_pane_meta(view, pane.id).map_or(0, |meta| meta.history.generation);
    push_display(out, generation);
}

fn history_limit(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, _)) = target_pane(view) else {
        return;
    };
    let node = view
        .state
        .first_window_link(window.id)
        .map(|link| link.session)
        .or(view.target.session)
        .map_or(Node::GlobalSession, |sid| {
            Node::Session(OptSessionId(sid.raw()))
        });
    let limit = option_u32(view, node, b"history-limit", DEFAULT_HISTORY_LIMIT);
    push_display(out, limit);
}

fn history_size(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let size = find_pane_meta(view, pane.id).map_or(0, |meta| meta.history.size);
    push_display(out, size);
}

fn insert_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.terminal_modes.insert);
    out.push(if on { b'1' } else { b'0' });
}

fn keypad_cursor_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id)
        .is_some_and(|meta| meta.key_modes.cursor_keys == CursorKeyMode::Application);
    out.push(if on { b'1' } else { b'0' });
}

fn keypad_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id)
        .is_some_and(|meta| meta.key_modes.keypad == KeypadMode::Application);
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_all_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.all());
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_any_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.any());
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_button_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.button());
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_sgr_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.sgr());
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_standard_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.standard());
    out.push(if on { b'1' } else { b'0' });
}

fn mouse_utf8_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.mouse_modes.utf8());
    out.push(if on { b'1' } else { b'0' });
}

fn origin_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_some_and(|meta| meta.terminal_modes.origin);
    out.push(if on { b'1' } else { b'0' });
}

fn pane_active(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    out.push(if window.active_pane == pane.id {
        b'1'
    } else {
        b'0'
    });
}

fn pane_at_bottom(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let edge = pane_edge_status(view, &pane);
    let target_end = i64::from(window.height) - i64::from(edge == PANE_STATUS_BOTTOM);
    let at_bottom = i64::from(rect.y) + i64::from(rect.height) == target_end;
    out.push(if at_bottom { b'1' } else { b'0' });
}

fn pane_at_left(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    out.push(if rect.x == 0 { b'1' } else { b'0' });
}

fn pane_at_right(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let at_right = i64::from(rect.x) + i64::from(rect.width) == i64::from(window.width);
    out.push(if at_right { b'1' } else { b'0' });
}

fn pane_at_top(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let edge = pane_edge_status(view, &pane);
    let target_top = i64::from(edge == PANE_STATUS_TOP);
    out.push(if i64::from(rect.y) == target_top {
        b'1'
    } else {
        b'0'
    });
}

fn pane_resolved_colour(
    view: &VariableView<'_>,
    window: &WindowSnapshot<'_>,
    pane: &PaneDetail<'_>,
    foreground: bool,
) -> Colour {
    let palette = find_pane_meta(view, pane.id).map_or(Colour::DEFAULT, |meta| {
        if foreground {
            meta.colours.fg
        } else {
            meta.colours.bg
        }
    });
    let pane_node = Node::Pane(OptPaneId(pane.id.raw()));
    let overlay = |opt_name: &[u8]| -> Colour {
        if let Some(raw) = option_bytes(view, pane_node, opt_name)
            && !raw.contains(&b'#')
            && let Ok(parsed) = parse_style(CellStyle::DEFAULT, raw)
        {
            let colour = if foreground {
                parsed.cell.fg
            } else {
                parsed.cell.bg
            };
            if colour != Colour::DEFAULT {
                return colour;
            }
        }
        palette
    };
    if window.active_pane == pane.id {
        let active = overlay(b"window-active-style");
        if active != Colour::DEFAULT {
            return active;
        }
    }
    overlay(b"window-style")
}

fn pane_bg(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    pane_resolved_colour(view, &window, &pane, false).write_into(out);
}

fn pane_bottom(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let bottom = i64::from(rect.y) + i64::from(rect.height) - 1;
    push_display(out, bottom);
}

fn pane_command_duration(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let Some(meta) = find_pane_meta(view, pane.id) else {
        return;
    };
    let Some(start) = meta.cmd_start_sec.filter(|&s| s != 0) else {
        return;
    };
    let end = if meta.cmd_running {
        i64::try_from(view.now_ms / 1_000).unwrap_or(i64::MAX)
    } else {
        meta.cmd_end_sec.unwrap_or(0)
    };
    let duration = end.saturating_sub(start).max(0);
    push_display(out, duration);
}

fn pane_command_end_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(sec) = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.cmd_end_sec)
        .filter(|&s| s != 0)
    {
        push_display(out, sec);
    }
}

fn pane_command_running(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let running = find_pane_meta(view, pane.id).is_some_and(|meta| meta.cmd_running);
    out.push(if running { b'1' } else { b'0' });
}

fn pane_command_start_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(sec) = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.cmd_start_sec)
        .filter(|&s| s != 0)
    {
        push_display(out, sec);
    }
}

fn pane_command_status(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(status) = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.cmd_status)
        .filter(|&s| s >= 0)
    {
        push_display(out, status);
    }
}

fn pane_default_shell<'a>(view: &'a VariableView<'a>, window: WindowId) -> &'a [u8] {
    let node = view
        .state
        .first_window_link(window)
        .map(|link| link.session)
        .or(view.target.session)
        .map_or(Node::GlobalSession, |sid| {
            Node::Session(OptSessionId(sid.raw()))
        });
    let shell = option_bytes(view, node, b"default-shell").unwrap_or(b"");
    if view.paths.is_absolute(shell) {
        shell
    } else {
        DEFAULT_SHELL
    }
}

fn pane_current_command(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let Some(meta) = find_pane_meta(view, pane.id) else {
        return;
    };
    let live = c_string_prefix(&meta.current_command);
    if !live.is_empty() {
        names::parse_window_name_into(live, out);
        return;
    }
    if meta.start_command.is_empty() {
        names::parse_window_name_into(pane_default_shell(view, window.id), out);
        return;
    }
    let start_len = out.len();
    for (idx, arg) in meta.start_command.iter().enumerate() {
        if idx > 0 {
            out.push(b' ');
        }
        vis::escape_into(c_string_prefix(arg), out);
    }
    if out.len() == start_len {
        names::parse_window_name_into(pane_default_shell(view, window.id), out);
        return;
    }
    let mut stack_buf = [0u8; 512];
    let escaped_len = out.len() - start_len;
    if escaped_len <= stack_buf.len() {
        stack_buf[..escaped_len].copy_from_slice(&out[start_len..]);
        out.truncate(start_len);
        names::parse_window_name_into(&stack_buf[..escaped_len], out);
    } else {
        let owned = out.split_off(start_len);
        names::parse_window_name_into(&owned, out);
    }
}

fn pane_current_path(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(meta) = find_pane_meta(view, pane.id)
        && meta.dead_status.is_none()
        && !meta.empty
    {
        out.extend_from_slice(c_string_prefix(&meta.working_directory));
    }
}

fn pane_dead(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let dead = find_pane_meta(view, pane.id).is_some_and(|meta| meta.dead_status.is_some());
    out.push(if dead { b'1' } else { b'0' });
}

fn pane_dead_signal(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(PaneExitStatus::Signaled(sig)) =
        find_pane_meta(view, pane.id).and_then(|meta| meta.dead_status)
    {
        push_display(out, sig);
    }
}

fn pane_dead_status(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(PaneExitStatus::Exited(code)) =
        find_pane_meta(view, pane.id).and_then(|meta| meta.dead_status)
    {
        push_display(out, code);
    }
}

fn pane_dead_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(meta) = find_pane_meta(view, pane.id)
        && meta.dead_status.is_some()
        && let Some(sec) = meta.dead_time_sec.filter(|&s| s > 0)
    {
        push_display(out, sec);
    }
}

fn pane_fg(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    pane_resolved_colour(view, &window, &pane, true).write_into(out);
}

fn pane_flags(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    if window.active_pane == pane.id {
        out.push(b'*');
    }
    if view.state.window_last_pane(window.id) == Some(pane.id) {
        out.push(b'-');
    }
    if view.state.window_zoomed_pane(window.id) == Some(pane.id) {
        out.push(b'Z');
    }
    if pane.flags.contains(PaneFlags::FLOATING) {
        out.push(b'F');
    }
    if pane.flags.contains(PaneFlags::OVER_ZOOM) {
        out.push(b'A');
    }
    if view.state.window_modal_pane(window.id) == Some(pane.id) {
        out.push(b'O');
    }
}

fn pane_floating_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    out.push(if pane.flags.contains(PaneFlags::FLOATING) {
        b'1'
    } else {
        b'0'
    });
}

fn pane_format(view: &VariableView<'_>, out: &mut Vec<u8>) {
    out.push(if view.target.kind == FormatKind::Pane {
        b'1'
    } else {
        b'0'
    });
}

fn pane_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.height);
}

fn pane_id(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, pane)) = target_pane(view) {
        push_display(out, pane.id);
    }
}

fn pane_in_mode(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, pane)) = target_pane(view) {
        let depth = view.modes.pane_mode_depth(pane.id);
        push_display(out, depth);
    }
}

fn pane_index(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    push_display(out, pane.index);
}

fn pane_input_off(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let off = find_pane_meta(view, pane.id).is_some_and(|meta| meta.input_off);
    out.push(if off { b'1' } else { b'0' });
}

fn pane_key_mode(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let mode = find_pane_meta(view, pane.id).map_or(ExtendedKeysMode::Standard, |meta| {
        meta.key_modes.extended_keys
    });
    let text: &[u8] = match mode {
        ExtendedKeysMode::Mode1 => b"Ext 1",
        ExtendedKeysMode::Mode2 => b"Ext 2",
        ExtendedKeysMode::Standard => b"VT10x",
    };
    out.extend_from_slice(text);
}

fn pane_last(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let is_last = view.state.window_last_pane(window.id) == Some(pane.id);
    out.push(if is_last { b'1' } else { b'0' });
}

fn pane_last_output_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(meta) = find_pane_meta(view, pane.id) {
        let secs = meta.last_activity_ms / 1_000;
        if secs > 0 {
            push_display(out, secs);
        }
    }
}

fn pane_last_prompt_time(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(sec) = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.last_prompt_sec)
        .filter(|&s| s != 0)
    {
        push_display(out, sec);
    }
}

fn pane_left(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.x);
}

fn pane_marked(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let marked = view
        .state
        .marked_pane()
        .is_some_and(|mark| mark.pane == pane.id);
    out.push(if marked { b'1' } else { b'0' });
}

fn pane_marked_set(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if target_pane(view).is_none() {
        return;
    }
    out.push(if view.state.marked_pane().is_some() {
        b'1'
    } else {
        b'0'
    });
}

fn pane_modal_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let modal = view.state.window_modal_pane(window.id) == Some(pane.id);
    out.push(if modal { b'1' } else { b'0' });
}

fn pane_mode(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, pane)) = target_pane(view)
        && let Some(kind) = view.modes.pane_top_mode(pane.id)
    {
        out.extend_from_slice(kind.name());
    }
}

fn pane_output_generation(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let generation = find_pane_meta(view, pane.id).map_or(0, |meta| meta.output.generation);
    push_display(out, generation);
}

fn pane_path(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    if let Some(meta) = find_pane_meta(view, pane.id) {
        out.extend_from_slice(c_string_prefix(&meta.path));
    }
}

fn pane_pb_progress(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let progress = find_pane_meta(view, pane.id).map_or(0, |meta| meta.progress_bar.progress);
    push_display(out, progress);
}

fn pane_pb_state(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let state = find_pane_meta(view, pane.id).map_or(b"hidden".as_slice(), |meta| {
        meta.progress_bar.state.as_bytes()
    });
    out.extend_from_slice(state);
}

fn pane_pid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let meta = find_pane_meta(view, pane.id);
    if meta.is_some_and(|m| m.dead_status.is_some()) {
        return;
    }
    let pid = meta
        .map(|m| m.current_pid)
        .filter(|&p| p != 0)
        .unwrap_or(pane.pid);
    if pid != 0 {
        push_display(out, pid);
    }
}

fn pane_pipe(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let open = find_pane_meta(view, pane.id).is_some_and(|meta| meta.pipe_open);
    out.push(if open { b'1' } else { b'0' });
}

fn pane_pipe_pid(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    if let Some(meta) = find_pane_meta(view, pane.id)
        && meta.pipe_open
        && let Some(pid) = meta.pipe_pid
    {
        push_display(out, pid);
    }
}

fn push_private_mode(out: &mut Vec<u8>, start: usize, active: bool, number: &[u8]) {
    if !active {
        return;
    }
    if out.len() > start {
        out.push(b',');
    }
    out.extend_from_slice(number);
}

fn pane_private_modes(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    let start = out.len();
    match find_pane_meta(view, pane.id) {
        Some(meta) => {
            push_private_mode(
                out,
                start,
                meta.key_modes.cursor_keys == CursorKeyMode::Application,
                b"1",
            );
            push_private_mode(out, start, meta.terminal_modes.origin, b"6");
            push_private_mode(out, start, meta.terminal_modes.wrap, b"7");
            push_private_mode(
                out,
                start,
                meta.cursor.blinking && meta.cursor.blinking_set,
                b"12",
            );
            push_private_mode(out, start, meta.cursor.visible, b"25");
            push_private_mode(out, start, meta.mouse_modes.standard(), b"1000");
            push_private_mode(out, start, meta.mouse_modes.button(), b"1002");
            push_private_mode(out, start, meta.mouse_modes.all(), b"1003");
            push_private_mode(out, start, meta.terminal_modes.focus_events, b"1004");
            push_private_mode(out, start, meta.mouse_modes.utf8(), b"1005");
            push_private_mode(out, start, meta.mouse_modes.sgr(), b"1006");
            push_private_mode(
                out,
                start,
                meta.key_modes.bracketed_paste == BracketedPasteMode::Enabled,
                b"2004",
            );
            push_private_mode(out, start, meta.terminal_modes.synchronized_output, b"2026");
            push_private_mode(out, start, meta.terminal_modes.theme_updates, b"2031");
        }
        None => {
            out.extend_from_slice(b"7,25");
        }
    }
}

fn pane_right(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let right = i64::from(rect.x) + i64::from(rect.width) - 1;
    push_display(out, right);
}

fn pane_search_string(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    if let Some(meta) = find_pane_meta(view, pane.id) {
        out.extend_from_slice(c_string_prefix(&meta.search_string));
    }
}

fn push_shell_single_quoted(input: &[u8], out: &mut Vec<u8>) {
    out.push(b'\'');
    for &byte in input {
        if byte == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(byte);
        }
    }
    out.push(b'\'');
}

fn pane_start_command(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    let Some(meta) = find_pane_meta(view, pane.id) else {
        return;
    };
    for (idx, arg) in meta.start_command.iter().enumerate() {
        if idx > 0 {
            out.push(b' ');
        }
        vis::escape_into(c_string_prefix(arg), out);
    }
}

fn pane_start_command_list(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    let Some(meta) = find_pane_meta(view, pane.id) else {
        return;
    };
    for (idx, arg) in meta.start_command.iter().enumerate() {
        if idx > 0 {
            out.push(b' ');
        }
        push_shell_single_quoted(c_string_prefix(arg), out);
    }
}

fn pane_start_path(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    if let Some(meta) = find_pane_meta(view, pane.id) {
        out.extend_from_slice(c_string_prefix(&meta.start_path));
    }
}

fn pane_synchronized(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let sync = option_u32(
        view,
        Node::Pane(OptPaneId(pane.id.raw())),
        b"synchronize-panes",
        0,
    ) != 0;
    out.push(if sync { b'1' } else { b'0' });
}

fn pane_tabs(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    let start = out.len();
    if let Some(stops) = find_pane_meta(view, pane.id).and_then(|meta| meta.tabs.as_deref()) {
        for &col in stops {
            if col >= rect.width {
                break;
            }
            if out.len() > start {
                out.push(b',');
            }
            push_display(out, col);
        }
        return;
    }
    let mut col = 8_u32;
    while col < rect.width {
        if out.len() > start {
            out.push(b',');
        }
        push_display(out, col);
        let Some(next) = col.checked_add(8) else {
            break;
        };
        col = next;
    }
}

fn pane_title(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    view.mark_present();
    if let Some(meta) = find_pane_meta(view, pane.id) {
        out.extend_from_slice(c_string_prefix(&meta.title));
    }
}

fn pane_top(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.y);
}

fn pane_tty(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((_, pane)) = target_pane(view) {
        view.mark_present();
        if let Some(meta) = find_pane_meta(view, pane.id)
            && !meta.tty.is_empty()
        {
            out.extend_from_slice(c_string_prefix(&meta.tty));
            return;
        }
        out.extend_from_slice(c_string_prefix(pane.tty));
    }
}

fn pane_unseen_changes(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let unseen = find_pane_meta(view, pane.id).is_some_and(|meta| meta.output.unseen_changes);
    out.push(if unseen { b'1' } else { b'0' });
}

fn pane_unzoomed_height(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, true);
    push_display(out, rect.height);
}

fn pane_unzoomed_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, true);
    push_display(out, rect.width);
}

fn pane_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.width);
}

fn pane_x(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.x);
}

fn pane_y(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let rect = pane_effective_rect(view, &window, &pane, false);
    push_display(out, rect.y);
}

fn pane_z(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    if let Some(z) = view.state.pane_z_index(window.id, pane.id) {
        push_display(out, z);
    }
}

fn pane_zoomed_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some((window, pane)) = target_pane(view) {
        out.push(
            if view.state.window_zoomed_pane(window.id) == Some(pane.id) {
                b'1'
            } else {
                b'0'
            },
        );
    }
}

fn scroll_region_lower(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((window, pane)) = target_pane(view) else {
        return;
    };
    let lower = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.scroll_region)
        .map_or_else(
            || {
                pane_effective_rect(view, &window, &pane, false)
                    .height
                    .saturating_sub(1)
            },
            |region| region.lower,
        );
    push_display(out, lower);
}

fn scroll_region_upper(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let upper = find_pane_meta(view, pane.id)
        .and_then(|meta| meta.scroll_region)
        .map_or(0, |region| region.upper);
    push_display(out, upper);
}

fn synchronized_output_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on =
        find_pane_meta(view, pane.id).is_some_and(|meta| meta.terminal_modes.synchronized_output);
    out.push(if on { b'1' } else { b'0' });
}

fn wrap_flag(view: &VariableView<'_>, out: &mut Vec<u8>) {
    let Some((_, pane)) = target_pane(view) else {
        return;
    };
    let on = find_pane_meta(view, pane.id).is_none_or(|meta| meta.terminal_modes.wrap);
    out.push(if on { b'1' } else { b'0' });
}
