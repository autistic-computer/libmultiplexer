use multiplexer_modes::copy::{LineNumberMode, ModeKeys};
use multiplexer_modes::prompt::{DEFAULT_WORD_SEPARATORS, KeyMode};
use multiplexer_options::{
    Node as OptNode, OptionStore, OptionValue, PaneId as OptPaneId, ScalarValue,
    SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{PaneId, SessionId, WindowId};
use multiplexer_text::key::KeyCode;

pub(crate) fn session_key_mode(options: &OptionStore, session: Option<SessionId>) -> KeyMode {
    let node = session.map_or(OptNode::GlobalSession, |id| {
        OptNode::Session(OptSessionId(id.raw()))
    });
    match read_choice_option(options, node, b"status-keys") {
        Some(1) => KeyMode::Vi,
        _ => KeyMode::Emacs,
    }
}

pub(crate) fn session_word_separators(
    options: &OptionStore,
    session: Option<SessionId>,
) -> Vec<u8> {
    let node = session.map_or(OptNode::GlobalSession, |id| {
        OptNode::Session(OptSessionId(id.raw()))
    });
    read_string_option(options, node, b"word-separators")
        .map_or_else(|| DEFAULT_WORD_SEPARATORS.to_vec(), <[u8]>::to_vec)
}

pub(crate) fn pane_mode_keys(options: &OptionStore, pane: PaneId) -> ModeKeys {
    match read_choice_option(options, OptNode::Pane(OptPaneId(pane.raw())), b"mode-keys") {
        Some(1) => ModeKeys::Vi,
        _ => ModeKeys::Emacs,
    }
}

pub(crate) fn pane_copy_mode_table(options: &OptionStore, pane: PaneId) -> &'static [u8] {
    match pane_mode_keys(options, pane) {
        ModeKeys::Emacs => b"copy-mode",
        ModeKeys::Vi => b"copy-mode-vi",
    }
}

pub(crate) fn pane_line_numbers_option(options: &OptionStore, pane: PaneId) -> LineNumberMode {
    match read_choice_option(
        options,
        OptNode::Pane(OptPaneId(pane.raw())),
        b"copy-mode-line-numbers",
    ) {
        Some(1) => LineNumberMode::Default,
        Some(2) => LineNumberMode::Absolute,
        Some(3) => LineNumberMode::Relative,
        Some(4) => LineNumberMode::Hybrid,
        _ => LineNumberMode::Off,
    }
}

pub(crate) fn window_display_panes_time(options: &OptionStore, window: WindowId) -> u32 {
    let raw = read_number_option(
        options,
        OptNode::Window(OptWindowId(window.raw())),
        b"display-panes-time",
    )
    .unwrap_or(1_000);
    if raw <= 0 {
        0
    } else {
        u32::try_from(raw).unwrap_or(u32::MAX)
    }
}

pub(crate) fn read_number_option(options: &OptionStore, node: OptNode, name: &[u8]) -> Option<i64> {
    let (_, entry) = options.get(node, name)?;
    match entry.value {
        OptionValue::Scalar(ScalarValue::Number(value)) => Some(value),
        _ => None,
    }
}

pub(crate) fn read_choice_option(options: &OptionStore, node: OptNode, name: &[u8]) -> Option<u32> {
    let (_, entry) = options.get(node, name)?;
    match entry.value {
        OptionValue::Scalar(ScalarValue::Choice(value)) => Some(value),
        _ => None,
    }
}

pub(super) fn read_flag_option(options: &OptionStore, node: OptNode, name: &[u8]) -> Option<bool> {
    let (_, entry) = options.get(node, name)?;
    match entry.value {
        OptionValue::Scalar(ScalarValue::Flag(value)) => Some(value),
        _ => None,
    }
}

pub(super) fn read_key_option(
    options: &OptionStore,
    node: OptNode,
    name: &[u8],
) -> Option<KeyCode> {
    let (_, entry) = options.get(node, name)?;
    match entry.value {
        OptionValue::Scalar(ScalarValue::Key(value)) => Some(value),
        _ => None,
    }
}

pub(super) fn read_string_option<'a>(
    options: &'a OptionStore,
    node: OptNode,
    name: &[u8],
) -> Option<&'a [u8]> {
    let (_, entry) = options.get(node, name)?;
    match &entry.value {
        OptionValue::Scalar(ScalarValue::String(bytes)) => Some(bytes.as_slice()),
        _ => None,
    }
}

pub(super) fn read_u32_option(
    options: &OptionStore,
    node: OptNode,
    name: &[u8],
    default: u32,
) -> u32 {
    match read_number_option(options, node, name) {
        Some(value) if value >= 0 => u32::try_from(value).unwrap_or(u32::MAX),
        _ => default,
    }
}
