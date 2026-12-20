use std::mem::offset_of;

use multiplexer_modes::copy::{
    Action as CopyAction, COMMAND_COUNT, CommandId as CopyCommandId, CopyArgs, CopyPipeArgs,
    CopySource, CursorDrag, FormatExpansion, IncrementalPrefix, IncrementalSearch, JumpChar,
    JumpKind, LineNumberMode, LineNumbers, LineSelection, ModeKeys, PipeArgs, PromptTarget,
    RecentreState, SearchDirection, SearchKind, SearchText, SelectionMode,
    Settings as CopySettings,
};

pub(crate) const COPY_ACTION_SET_PASTE: u32 = 1 << 0;
pub(crate) const COPY_ACTION_SET_CLIPBOARD: u32 = 1 << 1;
pub(crate) const COPY_ACTION_SCROLL_EXIT: u32 = 1 << 2;
pub(crate) const COPY_ACTION_HAS_PREFIX: u32 = 1 << 3;
pub(crate) const COPY_ACTION_HAS_COMMAND: u32 = 1 << 4;
pub(crate) const COPY_ACTION_HAS_TEXT: u32 = 1 << 5;
pub(crate) const COPY_ACTION_HAS_JUMP_CHAR: u32 = 1 << 6;
pub(crate) const COPY_ACTION_HAS_SELECTION_MODE: u32 = 1 << 7;

pub(crate) const COPY_PROMPT_TARGET_PROMPT: u32 = 1;
pub(crate) const COPY_PROMPT_TARGET_OUTPUT: u32 = 2;

pub(crate) const COPY_FORMAT_LITERAL: u32 = 1;
pub(crate) const COPY_FORMAT_EXPAND: u32 = 2;

pub(crate) const COPY_INCR_CURRENT: u32 = 1;
pub(crate) const COPY_INCR_FORWARD: u32 = 2;
pub(crate) const COPY_INCR_BACKWARD: u32 = 3;
pub(crate) const COPY_INCR_OTHER: u32 = 4;

pub(crate) const COPY_SOURCE_SAME_PANE: u32 = 1;
pub(crate) const COPY_SOURCE_OTHER_PANE: u32 = 2;
pub(crate) const COPY_SOURCE_VIEW: u32 = 3;

pub(crate) const MODE_KEYS_EMACS: u32 = 1;
pub(crate) const MODE_KEYS_VI: u32 = 2;

pub(crate) const CURSOR_DRAG_NONE: u32 = 0;
pub(crate) const CURSOR_DRAG_END_SELECTION: u32 = 1;
pub(crate) const CURSOR_DRAG_START_SELECTION: u32 = 2;

pub(crate) const LINE_SELECTION_NONE: u32 = 0;
pub(crate) const LINE_SELECTION_LEFT_RIGHT: u32 = 1;
pub(crate) const LINE_SELECTION_RIGHT_LEFT: u32 = 2;

pub(crate) const SELECTION_MODE_CHAR: u32 = 1;
pub(crate) const SELECTION_MODE_WORD: u32 = 2;
pub(crate) const SELECTION_MODE_LINE: u32 = 3;

pub(crate) const COPY_SETTINGS_RECTANGLE: u32 = 1 << 0;
pub(crate) const COPY_SETTINGS_SCROLL_EXIT: u32 = 1 << 1;
pub(crate) const COPY_SETTINGS_HIDE_POSITION: u32 = 1 << 2;
pub(crate) const COPY_SETTINGS_SHOW_MARK: u32 = 1 << 3;
pub(crate) const COPY_SETTINGS_REFRESH_ACTIVE: u32 = 1 << 4;
pub(crate) const COPY_SETTINGS_HAS_SEARCH: u32 = 1 << 5;
pub(crate) const COPY_SETTINGS_HAS_JUMP: u32 = 1 << 6;

pub(crate) const LINE_NUMBERS_OFF: u32 = 0;
pub(crate) const LINE_NUMBERS_FROM_OPTION: u32 = 1;
pub(crate) const LINE_NUMBERS_FORCED_DEFAULT: u32 = 2;

pub(crate) const LINE_NUMBER_MODE_OFF: u32 = 0;
pub(crate) const LINE_NUMBER_MODE_DEFAULT: u32 = 1;
pub(crate) const LINE_NUMBER_MODE_ABSOLUTE: u32 = 2;
pub(crate) const LINE_NUMBER_MODE_RELATIVE: u32 = 3;
pub(crate) const LINE_NUMBER_MODE_HYBRID: u32 = 4;

pub(crate) const RECENTRE_TOP: u32 = 1;
pub(crate) const RECENTRE_MIDDLE: u32 = 2;
pub(crate) const RECENTRE_BOTTOM: u32 = 3;

pub(crate) const SEARCH_DIR_UP: u32 = 1;
pub(crate) const SEARCH_DIR_DOWN: u32 = 2;

pub(crate) const SEARCH_KIND_LITERAL: u32 = 1;
pub(crate) const SEARCH_KIND_REGEX: u32 = 2;

pub(crate) const JUMP_KIND_FORWARD: u32 = 1;
pub(crate) const JUMP_KIND_BACKWARD: u32 = 2;
pub(crate) const JUMP_KIND_TO_FORWARD: u32 = 3;
pub(crate) const JUMP_KIND_TO_BACKWARD: u32 = 4;

pub(crate) const COPY_CMD_MOUSE_DRAG_START: u32 = 100;
pub(crate) const COPY_CMD_MOUSE_DRAG_UPDATE: u32 = 101;
pub(crate) const COPY_CMD_MOUSE_DRAG_RELEASE: u32 = 102;

const _: () = assert!(COMMAND_COUNT == 99);

trait SameType<Other> {}
impl<T> SameType<T> for T {}

const fn assert_field_type<T, F, Expected>(_accessor: fn(&T) -> *const F)
where
    F: SameType<Expected>,
{
}

/// Decoded copy-mode action and settings header for
/// `MUX_REQUEST_COPY_MODE_ACTION`.
///
/// Optional byte payloads follow in the request data buffer as little-endian
/// `u32` length-prefixed records in order: prefix, command, text, jump
/// character, saved search text and saved jump character. Each record is
/// present only when its corresponding bit in `action_flags` or
/// `settings_flags` is set. Enum fields use `MUX_COPY_*` constants from
/// `multiplexer.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct MuxCopyModeRequest {
    /// Copy-mode command ID (`1..=99`), or `100..=102` for mouse drag events.
    pub command: u32,
    /// Repeat prefix count (`1` when no count was given).
    pub repeat_count: u32,
    /// Bitmask of `MUX_COPY_ACTION_*` flags.
    pub action_flags: u32,
    /// Command-specific `MUX_COPY_*` parameter (`0` when unused).
    pub action_param: u32,
    /// Raw byte for `MUX_COPY_INCR_OTHER` (`0` otherwise).
    pub action_prefix_byte: u32,
    pub settings_source: u32,
    pub settings_mode_keys: u32,
    pub settings_cursor_drag: u32,
    pub settings_line_selection: u32,
    pub settings_selection_mode: u32,
    /// Bitmask of `MUX_COPY_SETTINGS_*` flags.
    pub settings_flags: u32,
    pub settings_line_numbers: u32,
    pub settings_line_numbers_option: u32,
    pub settings_recentre_state: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `settings_flags`.
    pub search_direction: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `settings_flags`.
    pub search_last_direction: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_SEARCH` is set in `settings_flags`.
    pub search_kind: u32,
    /// `0` unless `MUX_COPY_SETTINGS_HAS_JUMP` is set in `settings_flags`.
    pub jump_kind: u32,
    /// 0-based pane column for mouse drag commands (`0` otherwise).
    pub action_x: u32,
    /// 0-based pane row for mouse drag commands (`0` otherwise).
    pub action_y: u32,
}

const _: () = {
    assert!(size_of::<MuxCopyModeRequest>() == 80);
    assert!(size_of::<MuxCopyModeRequest>() == size_of::<u32>() * 20);
    assert!(align_of::<MuxCopyModeRequest>() == 4);
    assert!(offset_of!(MuxCopyModeRequest, command) == 0);
    assert!(offset_of!(MuxCopyModeRequest, repeat_count) == 4);
    assert!(offset_of!(MuxCopyModeRequest, action_flags) == 8);
    assert!(offset_of!(MuxCopyModeRequest, action_param) == 12);
    assert!(offset_of!(MuxCopyModeRequest, action_prefix_byte) == 16);
    assert!(offset_of!(MuxCopyModeRequest, settings_source) == 20);
    assert!(offset_of!(MuxCopyModeRequest, settings_mode_keys) == 24);
    assert!(offset_of!(MuxCopyModeRequest, settings_cursor_drag) == 28);
    assert!(offset_of!(MuxCopyModeRequest, settings_line_selection) == 32);
    assert!(offset_of!(MuxCopyModeRequest, settings_selection_mode) == 36);
    assert!(offset_of!(MuxCopyModeRequest, settings_flags) == 40);
    assert!(offset_of!(MuxCopyModeRequest, settings_line_numbers) == 44);
    assert!(offset_of!(MuxCopyModeRequest, settings_line_numbers_option) == 48);
    assert!(offset_of!(MuxCopyModeRequest, settings_recentre_state) == 52);
    assert!(offset_of!(MuxCopyModeRequest, search_direction) == 56);
    assert!(offset_of!(MuxCopyModeRequest, search_last_direction) == 60);
    assert!(offset_of!(MuxCopyModeRequest, search_kind) == 64);
    assert!(offset_of!(MuxCopyModeRequest, jump_kind) == 68);
    assert!(offset_of!(MuxCopyModeRequest, action_x) == 72);
    assert!(offset_of!(MuxCopyModeRequest, action_y) == 76);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.command);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.repeat_count);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.action_flags);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.action_param);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.action_prefix_byte);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_source);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_mode_keys);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_cursor_drag);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_line_selection);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_selection_mode);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_flags);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_line_numbers);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_line_numbers_option);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.settings_recentre_state);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.search_direction);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.search_last_direction);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.search_kind);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.jump_kind);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.action_x);
    assert_field_type::<MuxCopyModeRequest, _, u32>(|s| &raw const s.action_y);
};

struct EncodedAction<'a> {
    flags: u32,
    param: u32,
    prefix_byte: u32,
    x: u32,
    y: u32,
    prefix: Option<&'a [u8]>,
    command: Option<&'a [u8]>,
    text: Option<&'a [u8]>,
    jump_char: Option<&'a [u8]>,
}

impl EncodedAction<'_> {
    const fn plain() -> Self {
        Self {
            flags: 0,
            param: 0,
            prefix_byte: 0,
            x: 0,
            y: 0,
            prefix: None,
            command: None,
            text: None,
            jump_char: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EncodedCopySettings {
    pub(crate) source: u32,
    pub(crate) mode_keys: u32,
    pub(crate) cursor_drag: u32,
    pub(crate) line_selection: u32,
    pub(crate) selection_mode: u32,
    pub(crate) flags: u32,
    pub(crate) line_numbers: u32,
    pub(crate) line_numbers_option: u32,
    pub(crate) recentre_state: u32,
    pub(crate) search_direction: u32,
    pub(crate) search_last_direction: u32,
    pub(crate) search_kind: u32,
    pub(crate) jump_kind: u32,
}

pub(crate) fn encode_copy_settings(settings: &CopySettings) -> EncodedCopySettings {
    let mut flags = encode_settings_booleans(settings);
    let (search_direction, search_last_direction, search_kind) = match &settings.search {
        Some(search) => {
            flags |= COPY_SETTINGS_HAS_SEARCH;
            (
                encode_search_direction(search.direction),
                encode_search_direction(search.last_direction),
                encode_search_kind(search.kind),
            )
        }
        None => (0, 0, 0),
    };
    let jump_kind = match &settings.jump {
        Some(jump) => {
            flags |= COPY_SETTINGS_HAS_JUMP;
            encode_jump_kind(jump.kind)
        }
        None => 0,
    };
    EncodedCopySettings {
        source: encode_copy_source(settings.source),
        mode_keys: encode_mode_keys(settings.mode_keys),
        cursor_drag: encode_cursor_drag(settings.cursor_drag),
        line_selection: encode_line_selection(settings.line_selection),
        selection_mode: encode_selection_mode(settings.selection_mode),
        flags,
        line_numbers: encode_line_numbers(settings.line_numbers),
        line_numbers_option: encode_line_number_mode(settings.line_numbers_option),
        recentre_state: encode_recentre_state(settings.recentre_state),
        search_direction,
        search_last_direction,
        search_kind,
        jump_kind,
    }
}

pub(crate) fn encode_copy_mode<'a>(
    action: &'a CopyAction,
    settings: &'a CopySettings,
    repeat_count: u32,
) -> (MuxCopyModeRequest, Vec<&'a [u8]>) {
    let encoded = encode_action_parts(action);
    let mut records = Vec::with_capacity(6);
    if let Some(prefix) = encoded.prefix {
        records.push(prefix);
    }
    if let Some(command) = encoded.command {
        records.push(command);
    }
    if let Some(text) = encoded.text {
        records.push(text);
    }
    if let Some(jump_char) = encoded.jump_char {
        records.push(jump_char);
    }
    if let Some(search) = &settings.search {
        records.push(search.text.as_slice());
    }
    if let Some(jump) = &settings.jump {
        records.push(jump.character.as_bytes());
    }
    let s = encode_copy_settings(settings);
    let header = MuxCopyModeRequest {
        command: encode_action_command(action),
        repeat_count,
        action_flags: encoded.flags,
        action_param: encoded.param,
        action_prefix_byte: encoded.prefix_byte,
        settings_source: s.source,
        settings_mode_keys: s.mode_keys,
        settings_cursor_drag: s.cursor_drag,
        settings_line_selection: s.line_selection,
        settings_selection_mode: s.selection_mode,
        settings_flags: s.flags,
        settings_line_numbers: s.line_numbers,
        settings_line_numbers_option: s.line_numbers_option,
        settings_recentre_state: s.recentre_state,
        search_direction: s.search_direction,
        search_last_direction: s.search_last_direction,
        search_kind: s.search_kind,
        jump_kind: s.jump_kind,
        action_x: encoded.x,
        action_y: encoded.y,
    };
    (header, records)
}

fn encode_action_command(action: &CopyAction) -> u32 {
    match action.command_id() {
        Some(id) => encode_command_id(id),
        None => match action {
            CopyAction::MouseDragStart { .. } => COPY_CMD_MOUSE_DRAG_START,
            CopyAction::MouseDragUpdate { .. } => COPY_CMD_MOUSE_DRAG_UPDATE,
            CopyAction::MouseDragRelease { .. } => COPY_CMD_MOUSE_DRAG_RELEASE,
            _ => unreachable!("every non-mouse action has a command id"),
        },
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive match over all 99 copy-mode action variants"
)]
fn encode_action_parts(action: &CopyAction) -> EncodedAction<'_> {
    match action {
        CopyAction::AppendSelection
        | CopyAction::AppendSelectionAndCancel
        | CopyAction::BackToIndentation
        | CopyAction::BeginSelection
        | CopyAction::BottomLine
        | CopyAction::Cancel
        | CopyAction::ClearSelection
        | CopyAction::CursorCentreHorizontal
        | CopyAction::CursorCentreVertical
        | CopyAction::CursorDown
        | CopyAction::CursorDownAndCancel
        | CopyAction::CursorLeft
        | CopyAction::CursorRight
        | CopyAction::CursorUp
        | CopyAction::EndOfLine
        | CopyAction::HalfpageDown
        | CopyAction::HalfpageDownAndCancel
        | CopyAction::HalfpageUp
        | CopyAction::HistoryBottom
        | CopyAction::HistoryTop
        | CopyAction::JumpAgain
        | CopyAction::JumpReverse
        | CopyAction::JumpToMark
        | CopyAction::LineNumbersOff
        | CopyAction::LineNumbersOn
        | CopyAction::LineNumbersToggle
        | CopyAction::MiddleLine
        | CopyAction::NextMatchingBracket
        | CopyAction::NextParagraph
        | CopyAction::NextSpace
        | CopyAction::NextSpaceEnd
        | CopyAction::NextWord
        | CopyAction::NextWordEnd
        | CopyAction::OtherEnd
        | CopyAction::PageDown
        | CopyAction::PageDownAndCancel
        | CopyAction::PageUp
        | CopyAction::PreviousMatchingBracket
        | CopyAction::PreviousParagraph
        | CopyAction::PreviousSpace
        | CopyAction::PreviousWord
        | CopyAction::RecentreTopBottom
        | CopyAction::RectangleOff
        | CopyAction::RectangleOn
        | CopyAction::RectangleToggle
        | CopyAction::RefreshNow
        | CopyAction::RefreshOff
        | CopyAction::RefreshOn
        | CopyAction::RefreshToggle
        | CopyAction::ScrollBottom
        | CopyAction::ScrollDown
        | CopyAction::ScrollDownAndCancel
        | CopyAction::ScrollExitOff
        | CopyAction::ScrollExitOn
        | CopyAction::ScrollExitToggle
        | CopyAction::ScrollMiddle
        | CopyAction::ScrollTop
        | CopyAction::ScrollUp
        | CopyAction::SearchAgain
        | CopyAction::SearchReverse
        | CopyAction::SelectLine
        | CopyAction::SelectWord
        | CopyAction::SetMark
        | CopyAction::StartOfLine
        | CopyAction::StopSelection
        | CopyAction::TogglePosition
        | CopyAction::TopLine => EncodedAction::plain(),
        CopyAction::CopyEndOfLine(args)
        | CopyAction::CopyEndOfLineAndCancel(args)
        | CopyAction::CopyLine(args)
        | CopyAction::CopyLineAndCancel(args)
        | CopyAction::CopySelection(args)
        | CopyAction::CopySelectionAndCancel(args)
        | CopyAction::CopySelectionNoClear(args) => encode_copy_args(args),
        CopyAction::CopyPipe(args)
        | CopyAction::CopyPipeAndCancel(args)
        | CopyAction::CopyPipeEndOfLine(args)
        | CopyAction::CopyPipeEndOfLineAndCancel(args)
        | CopyAction::CopyPipeLine(args)
        | CopyAction::CopyPipeLineAndCancel(args)
        | CopyAction::CopyPipeNoClear(args) => encode_copy_pipe_args(args),
        CopyAction::Pipe(args)
        | CopyAction::PipeAndCancel(args)
        | CopyAction::PipeNoClear(args) => encode_pipe_args(args),
        CopyAction::GotoLine { text } => EncodedAction {
            flags: COPY_ACTION_HAS_TEXT,
            text: Some(text.as_slice()),
            ..EncodedAction::plain()
        },
        CopyAction::JumpBackward { character }
        | CopyAction::JumpForward { character }
        | CopyAction::JumpToBackward { character }
        | CopyAction::JumpToForward { character } => encode_jump_char(character.as_ref()),
        CopyAction::NextPrompt { target } | CopyAction::PreviousPrompt { target } => {
            EncodedAction {
                param: encode_prompt_target(*target),
                ..EncodedAction::plain()
            }
        }
        CopyAction::ScrollToMouse { scroll_exit } => EncodedAction {
            flags: if *scroll_exit {
                COPY_ACTION_SCROLL_EXIT
            } else {
                0
            },
            ..EncodedAction::plain()
        },
        CopyAction::SearchBackward { text }
        | CopyAction::SearchBackwardText { text }
        | CopyAction::SearchForward { text }
        | CopyAction::SearchForwardText { text } => encode_search_text(text.as_ref()),
        CopyAction::SearchBackwardIncremental(search)
        | CopyAction::SearchForwardIncremental(search) => encode_incremental_search(search),
        CopyAction::SelectionMode { mode } => match mode {
            Some(selection) => EncodedAction {
                flags: COPY_ACTION_HAS_SELECTION_MODE,
                param: encode_selection_mode(*selection),
                ..EncodedAction::plain()
            },
            None => EncodedAction::plain(),
        },
        CopyAction::MouseDragStart { x, y }
        | CopyAction::MouseDragUpdate { x, y }
        | CopyAction::MouseDragRelease { x, y } => EncodedAction {
            x: *x,
            y: *y,
            ..EncodedAction::plain()
        },
    }
}

fn encode_copy_args(args: &CopyArgs) -> EncodedAction<'_> {
    let mut flags = 0_u32;
    if args.set_paste {
        flags |= COPY_ACTION_SET_PASTE;
    }
    if args.set_clipboard {
        flags |= COPY_ACTION_SET_CLIPBOARD;
    }
    let prefix = args.prefix.as_deref();
    if prefix.is_some() {
        flags |= COPY_ACTION_HAS_PREFIX;
    }
    EncodedAction {
        flags,
        prefix,
        ..EncodedAction::plain()
    }
}

fn encode_copy_pipe_args(args: &CopyPipeArgs) -> EncodedAction<'_> {
    let mut flags = 0_u32;
    if args.set_paste {
        flags |= COPY_ACTION_SET_PASTE;
    }
    if args.set_clipboard {
        flags |= COPY_ACTION_SET_CLIPBOARD;
    }
    let prefix = args.prefix.as_deref();
    if prefix.is_some() {
        flags |= COPY_ACTION_HAS_PREFIX;
    }
    let command = args.command.as_deref();
    if command.is_some() {
        flags |= COPY_ACTION_HAS_COMMAND;
    }
    EncodedAction {
        flags,
        prefix,
        command,
        ..EncodedAction::plain()
    }
}

fn encode_pipe_args(args: &PipeArgs) -> EncodedAction<'_> {
    let command = args.command.as_deref();
    let flags = if command.is_some() {
        COPY_ACTION_HAS_COMMAND
    } else {
        0
    };
    EncodedAction {
        flags,
        command,
        ..EncodedAction::plain()
    }
}

fn encode_jump_char(character: Option<&JumpChar>) -> EncodedAction<'_> {
    match character {
        Some(ch) => EncodedAction {
            flags: COPY_ACTION_HAS_JUMP_CHAR,
            jump_char: Some(ch.as_bytes()),
            ..EncodedAction::plain()
        },
        None => EncodedAction::plain(),
    }
}

fn encode_search_text(text: Option<&SearchText>) -> EncodedAction<'_> {
    match text {
        Some(search) => EncodedAction {
            flags: COPY_ACTION_HAS_TEXT,
            param: encode_format_expansion(search.expansion),
            text: Some(search.bytes.as_slice()),
            ..EncodedAction::plain()
        },
        None => EncodedAction::plain(),
    }
}

fn encode_incremental_search(search: &IncrementalSearch) -> EncodedAction<'_> {
    let (param, prefix_byte) = match search.prefix {
        IncrementalPrefix::Current => (COPY_INCR_CURRENT, 0),
        IncrementalPrefix::Forward => (COPY_INCR_FORWARD, 0),
        IncrementalPrefix::Backward => (COPY_INCR_BACKWARD, 0),
        IncrementalPrefix::Other(byte) => (COPY_INCR_OTHER, u32::from(byte)),
    };
    EncodedAction {
        flags: COPY_ACTION_HAS_TEXT,
        param,
        prefix_byte,
        text: Some(search.text.as_slice()),
        ..EncodedAction::plain()
    }
}

const fn encode_settings_booleans(settings: &CopySettings) -> u32 {
    let mut flags = 0_u32;
    if settings.rectangle {
        flags |= COPY_SETTINGS_RECTANGLE;
    }
    if settings.scroll_exit {
        flags |= COPY_SETTINGS_SCROLL_EXIT;
    }
    if settings.hide_position {
        flags |= COPY_SETTINGS_HIDE_POSITION;
    }
    if settings.show_mark {
        flags |= COPY_SETTINGS_SHOW_MARK;
    }
    if settings.refresh_active {
        flags |= COPY_SETTINGS_REFRESH_ACTIVE;
    }
    flags
}

const fn encode_prompt_target(target: PromptTarget) -> u32 {
    match target {
        PromptTarget::Prompt => COPY_PROMPT_TARGET_PROMPT,
        PromptTarget::Output => COPY_PROMPT_TARGET_OUTPUT,
    }
}

const fn encode_format_expansion(expansion: FormatExpansion) -> u32 {
    match expansion {
        FormatExpansion::Literal => COPY_FORMAT_LITERAL,
        FormatExpansion::Expand => COPY_FORMAT_EXPAND,
    }
}

const fn encode_copy_source(source: CopySource) -> u32 {
    match source {
        CopySource::SamePane => COPY_SOURCE_SAME_PANE,
        CopySource::OtherPane => COPY_SOURCE_OTHER_PANE,
        CopySource::View => COPY_SOURCE_VIEW,
    }
}

const fn encode_mode_keys(keys: ModeKeys) -> u32 {
    match keys {
        ModeKeys::Emacs => MODE_KEYS_EMACS,
        ModeKeys::Vi => MODE_KEYS_VI,
    }
}

const fn encode_cursor_drag(drag: CursorDrag) -> u32 {
    match drag {
        CursorDrag::None => CURSOR_DRAG_NONE,
        CursorDrag::EndSelection => CURSOR_DRAG_END_SELECTION,
        CursorDrag::StartSelection => CURSOR_DRAG_START_SELECTION,
    }
}

const fn encode_line_selection(selection: LineSelection) -> u32 {
    match selection {
        LineSelection::None => LINE_SELECTION_NONE,
        LineSelection::LeftRight => LINE_SELECTION_LEFT_RIGHT,
        LineSelection::RightLeft => LINE_SELECTION_RIGHT_LEFT,
    }
}

const fn encode_selection_mode(mode: SelectionMode) -> u32 {
    match mode {
        SelectionMode::Char => SELECTION_MODE_CHAR,
        SelectionMode::Word => SELECTION_MODE_WORD,
        SelectionMode::Line => SELECTION_MODE_LINE,
    }
}

const fn encode_line_numbers(numbers: LineNumbers) -> u32 {
    match numbers {
        LineNumbers::Off => LINE_NUMBERS_OFF,
        LineNumbers::FromOption => LINE_NUMBERS_FROM_OPTION,
        LineNumbers::ForcedDefault => LINE_NUMBERS_FORCED_DEFAULT,
    }
}

const fn encode_line_number_mode(mode: LineNumberMode) -> u32 {
    match mode {
        LineNumberMode::Off => LINE_NUMBER_MODE_OFF,
        LineNumberMode::Default => LINE_NUMBER_MODE_DEFAULT,
        LineNumberMode::Absolute => LINE_NUMBER_MODE_ABSOLUTE,
        LineNumberMode::Relative => LINE_NUMBER_MODE_RELATIVE,
        LineNumberMode::Hybrid => LINE_NUMBER_MODE_HYBRID,
    }
}

const fn encode_recentre_state(state: RecentreState) -> u32 {
    match state {
        RecentreState::Top => RECENTRE_TOP,
        RecentreState::Middle => RECENTRE_MIDDLE,
        RecentreState::Bottom => RECENTRE_BOTTOM,
    }
}

const fn encode_search_direction(direction: SearchDirection) -> u32 {
    match direction {
        SearchDirection::Up => SEARCH_DIR_UP,
        SearchDirection::Down => SEARCH_DIR_DOWN,
    }
}

const fn encode_search_kind(kind: SearchKind) -> u32 {
    match kind {
        SearchKind::Literal => SEARCH_KIND_LITERAL,
        SearchKind::Regex => SEARCH_KIND_REGEX,
    }
}

const fn encode_jump_kind(kind: JumpKind) -> u32 {
    match kind {
        JumpKind::Forward => JUMP_KIND_FORWARD,
        JumpKind::Backward => JUMP_KIND_BACKWARD,
        JumpKind::ToForward => JUMP_KIND_TO_FORWARD,
        JumpKind::ToBackward => JUMP_KIND_TO_BACKWARD,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive mapping of all 99 copy-mode command ids"
)]
const fn encode_command_id(id: CopyCommandId) -> u32 {
    match id {
        CopyCommandId::AppendSelection => 1,
        CopyCommandId::AppendSelectionAndCancel => 2,
        CopyCommandId::BackToIndentation => 3,
        CopyCommandId::BeginSelection => 4,
        CopyCommandId::BottomLine => 5,
        CopyCommandId::Cancel => 6,
        CopyCommandId::ClearSelection => 7,
        CopyCommandId::CopyEndOfLine => 8,
        CopyCommandId::CopyEndOfLineAndCancel => 9,
        CopyCommandId::CopyLine => 10,
        CopyCommandId::CopyLineAndCancel => 11,
        CopyCommandId::CopyPipe => 12,
        CopyCommandId::CopyPipeAndCancel => 13,
        CopyCommandId::CopyPipeEndOfLine => 14,
        CopyCommandId::CopyPipeEndOfLineAndCancel => 15,
        CopyCommandId::CopyPipeLine => 16,
        CopyCommandId::CopyPipeLineAndCancel => 17,
        CopyCommandId::CopyPipeNoClear => 18,
        CopyCommandId::CopySelection => 19,
        CopyCommandId::CopySelectionAndCancel => 20,
        CopyCommandId::CopySelectionNoClear => 21,
        CopyCommandId::CursorCentreHorizontal => 22,
        CopyCommandId::CursorCentreVertical => 23,
        CopyCommandId::CursorDown => 24,
        CopyCommandId::CursorDownAndCancel => 25,
        CopyCommandId::CursorLeft => 26,
        CopyCommandId::CursorRight => 27,
        CopyCommandId::CursorUp => 28,
        CopyCommandId::EndOfLine => 29,
        CopyCommandId::GotoLine => 30,
        CopyCommandId::HalfpageDown => 31,
        CopyCommandId::HalfpageDownAndCancel => 32,
        CopyCommandId::HalfpageUp => 33,
        CopyCommandId::HistoryBottom => 34,
        CopyCommandId::HistoryTop => 35,
        CopyCommandId::JumpAgain => 36,
        CopyCommandId::JumpBackward => 37,
        CopyCommandId::JumpForward => 38,
        CopyCommandId::JumpReverse => 39,
        CopyCommandId::JumpToBackward => 40,
        CopyCommandId::JumpToForward => 41,
        CopyCommandId::JumpToMark => 42,
        CopyCommandId::LineNumbersOff => 43,
        CopyCommandId::LineNumbersOn => 44,
        CopyCommandId::LineNumbersToggle => 45,
        CopyCommandId::MiddleLine => 46,
        CopyCommandId::NextMatchingBracket => 47,
        CopyCommandId::NextParagraph => 48,
        CopyCommandId::NextPrompt => 49,
        CopyCommandId::NextSpace => 50,
        CopyCommandId::NextSpaceEnd => 51,
        CopyCommandId::NextWord => 52,
        CopyCommandId::NextWordEnd => 53,
        CopyCommandId::OtherEnd => 54,
        CopyCommandId::PageDown => 55,
        CopyCommandId::PageDownAndCancel => 56,
        CopyCommandId::PageUp => 57,
        CopyCommandId::Pipe => 58,
        CopyCommandId::PipeAndCancel => 59,
        CopyCommandId::PipeNoClear => 60,
        CopyCommandId::PreviousMatchingBracket => 61,
        CopyCommandId::PreviousParagraph => 62,
        CopyCommandId::PreviousPrompt => 63,
        CopyCommandId::PreviousSpace => 64,
        CopyCommandId::PreviousWord => 65,
        CopyCommandId::RecentreTopBottom => 66,
        CopyCommandId::RectangleOff => 67,
        CopyCommandId::RectangleOn => 68,
        CopyCommandId::RectangleToggle => 69,
        CopyCommandId::RefreshNow => 70,
        CopyCommandId::RefreshOff => 71,
        CopyCommandId::RefreshOn => 72,
        CopyCommandId::RefreshToggle => 73,
        CopyCommandId::ScrollBottom => 74,
        CopyCommandId::ScrollDown => 75,
        CopyCommandId::ScrollDownAndCancel => 76,
        CopyCommandId::ScrollExitOff => 77,
        CopyCommandId::ScrollExitOn => 78,
        CopyCommandId::ScrollExitToggle => 79,
        CopyCommandId::ScrollMiddle => 80,
        CopyCommandId::ScrollToMouse => 81,
        CopyCommandId::ScrollTop => 82,
        CopyCommandId::ScrollUp => 83,
        CopyCommandId::SearchAgain => 84,
        CopyCommandId::SearchBackward => 85,
        CopyCommandId::SearchBackwardIncremental => 86,
        CopyCommandId::SearchBackwardText => 87,
        CopyCommandId::SearchForward => 88,
        CopyCommandId::SearchForwardIncremental => 89,
        CopyCommandId::SearchForwardText => 90,
        CopyCommandId::SearchReverse => 91,
        CopyCommandId::SelectLine => 92,
        CopyCommandId::SelectWord => 93,
        CopyCommandId::SelectionMode => 94,
        CopyCommandId::SetMark => 95,
        CopyCommandId::StartOfLine => 96,
        CopyCommandId::StopSelection => 97,
        CopyCommandId::TogglePosition => 98,
        CopyCommandId::TopLine => 99,
    }
}
