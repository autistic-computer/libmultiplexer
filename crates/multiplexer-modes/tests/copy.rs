use std::collections::BTreeSet;

use multiplexer_modes::copy::{
    ARGUMENTS_MAX, Action, ActionKind, ArgsTemplate, COMMAND_BYTES_MAX, COMMAND_COUNT,
    COMMAND_TABLE, ClearPolicy, CopyArgs, CopyPipeArgs, CopySource, CursorDrag, DecodeError,
    DecodeOutcome, Decoded, Fix, FormatExpansion, IncrementalPrefix, IncrementalSearch, JumpChar,
    LineNumberMode, LineNumbers, LineSelection, ModeKeys, PipeArgs, PromptTarget, SearchText,
    SelectionMode, Settings, SettingsChange, decode, lookup,
};

fn decode_literal(arguments: &[&[u8]]) -> Result<Decoded, DecodeError> {
    let outcome = decode(arguments, FormatExpansion::Literal);
    assert_eq!(outcome.fix, None);
    outcome.result
}

fn default_copy_args() -> CopyArgs {
    CopyArgs {
        set_paste: true,
        set_clipboard: true,
        prefix: None,
    }
}

fn default_copy_pipe_args() -> CopyPipeArgs {
    CopyPipeArgs {
        set_paste: true,
        set_clipboard: true,
        command: None,
        prefix: None,
    }
}

fn default_pipe_args() -> PipeArgs {
    PipeArgs { command: None }
}

fn minimal_command_cases() -> Vec<(Vec<&'static [u8]>, Action, ActionKind)> {
    let jump_a = JumpChar::from_first_char(b"a");
    vec![
        (
            vec![b"append-selection"],
            Action::AppendSelection,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"append-selection-and-cancel"],
            Action::AppendSelectionAndCancel,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"back-to-indentation"],
            Action::BackToIndentation,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"begin-selection"],
            Action::BeginSelection,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"bottom-line"],
            Action::BottomLine,
            ActionKind::NeedsPane,
        ),
        (vec![b"cancel"], Action::Cancel, ActionKind::Mode),
        (
            vec![b"clear-selection"],
            Action::ClearSelection,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-end-of-line"],
            Action::CopyEndOfLine(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-end-of-line-and-cancel"],
            Action::CopyEndOfLineAndCancel(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-line"],
            Action::CopyLine(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-line-and-cancel"],
            Action::CopyLineAndCancel(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe"],
            Action::CopyPipe(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-and-cancel"],
            Action::CopyPipeAndCancel(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-end-of-line"],
            Action::CopyPipeEndOfLine(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-end-of-line-and-cancel"],
            Action::CopyPipeEndOfLineAndCancel(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-line"],
            Action::CopyPipeLine(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-line-and-cancel"],
            Action::CopyPipeLineAndCancel(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-pipe-no-clear"],
            Action::CopyPipeNoClear(default_copy_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-selection"],
            Action::CopySelection(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-selection-and-cancel"],
            Action::CopySelectionAndCancel(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"copy-selection-no-clear"],
            Action::CopySelectionNoClear(default_copy_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-centre-horizontal"],
            Action::CursorCentreHorizontal,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-centre-vertical"],
            Action::CursorCentreVertical,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-down"],
            Action::CursorDown,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-down-and-cancel"],
            Action::CursorDownAndCancel,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-left"],
            Action::CursorLeft,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"cursor-right"],
            Action::CursorRight,
            ActionKind::NeedsPane,
        ),
        (vec![b"cursor-up"], Action::CursorUp, ActionKind::NeedsPane),
        (
            vec![b"end-of-line"],
            Action::EndOfLine,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"goto-line", b"10"],
            Action::GotoLine {
                text: b"10".to_vec(),
            },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"halfpage-down"],
            Action::HalfpageDown,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"halfpage-down-and-cancel"],
            Action::HalfpageDownAndCancel,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"halfpage-up"],
            Action::HalfpageUp,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"history-bottom"],
            Action::HistoryBottom,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"history-top"],
            Action::HistoryTop,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-again"],
            Action::JumpAgain,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-backward", b"a"],
            Action::JumpBackward { character: jump_a },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-forward", b"a"],
            Action::JumpForward { character: jump_a },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-reverse"],
            Action::JumpReverse,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-to-backward", b"a"],
            Action::JumpToBackward { character: jump_a },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-to-forward", b"a"],
            Action::JumpToForward { character: jump_a },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"jump-to-mark"],
            Action::JumpToMark,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"line-numbers-off"],
            Action::LineNumbersOff,
            ActionKind::Mode,
        ),
        (
            vec![b"line-numbers-on"],
            Action::LineNumbersOn,
            ActionKind::Mode,
        ),
        (
            vec![b"line-numbers-toggle"],
            Action::LineNumbersToggle,
            ActionKind::Mode,
        ),
        (
            vec![b"middle-line"],
            Action::MiddleLine,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"next-matching-bracket"],
            Action::NextMatchingBracket,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"next-paragraph"],
            Action::NextParagraph,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"next-prompt"],
            Action::NextPrompt {
                target: PromptTarget::Prompt,
            },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"next-space"],
            Action::NextSpace,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"next-space-end"],
            Action::NextSpaceEnd,
            ActionKind::NeedsPane,
        ),
        (vec![b"next-word"], Action::NextWord, ActionKind::NeedsPane),
        (
            vec![b"next-word-end"],
            Action::NextWordEnd,
            ActionKind::NeedsPane,
        ),
        (vec![b"other-end"], Action::OtherEnd, ActionKind::NeedsPane),
        (vec![b"page-down"], Action::PageDown, ActionKind::NeedsPane),
        (
            vec![b"page-down-and-cancel"],
            Action::PageDownAndCancel,
            ActionKind::NeedsPane,
        ),
        (vec![b"page-up"], Action::PageUp, ActionKind::NeedsPane),
        (
            vec![b"pipe"],
            Action::Pipe(default_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"pipe-and-cancel"],
            Action::PipeAndCancel(default_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"pipe-no-clear"],
            Action::PipeNoClear(default_pipe_args()),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"previous-matching-bracket"],
            Action::PreviousMatchingBracket,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"previous-paragraph"],
            Action::PreviousParagraph,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"previous-prompt"],
            Action::PreviousPrompt {
                target: PromptTarget::Prompt,
            },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"previous-space"],
            Action::PreviousSpace,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"previous-word"],
            Action::PreviousWord,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"recentre-top-bottom"],
            Action::RecentreTopBottom,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"rectangle-off"],
            Action::RectangleOff,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"rectangle-on"],
            Action::RectangleOn,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"rectangle-toggle"],
            Action::RectangleToggle,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"refresh-now"],
            Action::RefreshNow,
            ActionKind::NeedsPane,
        ),
        (vec![b"refresh-off"], Action::RefreshOff, ActionKind::Mode),
        (vec![b"refresh-on"], Action::RefreshOn, ActionKind::Mode),
        (
            vec![b"refresh-toggle"],
            Action::RefreshToggle,
            ActionKind::Mode,
        ),
        (
            vec![b"scroll-bottom"],
            Action::ScrollBottom,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"scroll-down"],
            Action::ScrollDown,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"scroll-down-and-cancel"],
            Action::ScrollDownAndCancel,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"scroll-exit-off"],
            Action::ScrollExitOff,
            ActionKind::Mode,
        ),
        (
            vec![b"scroll-exit-on"],
            Action::ScrollExitOn,
            ActionKind::Mode,
        ),
        (
            vec![b"scroll-exit-toggle"],
            Action::ScrollExitToggle,
            ActionKind::Mode,
        ),
        (
            vec![b"scroll-middle"],
            Action::ScrollMiddle,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"scroll-to-mouse"],
            Action::ScrollToMouse { scroll_exit: false },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"scroll-top"],
            Action::ScrollTop,
            ActionKind::NeedsPane,
        ),
        (vec![b"scroll-up"], Action::ScrollUp, ActionKind::NeedsPane),
        (
            vec![b"search-again"],
            Action::SearchAgain,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-backward"],
            Action::SearchBackward { text: None },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-backward-incremental", b"=hi"],
            Action::SearchBackwardIncremental(IncrementalSearch {
                prefix: IncrementalPrefix::Current,
                text: b"hi".to_vec(),
            }),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-backward-text"],
            Action::SearchBackwardText { text: None },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-forward"],
            Action::SearchForward { text: None },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-forward-incremental", b"=hi"],
            Action::SearchForwardIncremental(IncrementalSearch {
                prefix: IncrementalPrefix::Current,
                text: b"hi".to_vec(),
            }),
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-forward-text"],
            Action::SearchForwardText { text: None },
            ActionKind::NeedsPane,
        ),
        (
            vec![b"search-reverse"],
            Action::SearchReverse,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"select-line"],
            Action::SelectLine,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"select-word"],
            Action::SelectWord,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"selection-mode"],
            Action::SelectionMode {
                mode: Some(SelectionMode::Char),
            },
            ActionKind::NeedsPane,
        ),
        (vec![b"set-mark"], Action::SetMark, ActionKind::NeedsPane),
        (
            vec![b"start-of-line"],
            Action::StartOfLine,
            ActionKind::NeedsPane,
        ),
        (
            vec![b"stop-selection"],
            Action::StopSelection,
            ActionKind::Mode,
        ),
        (
            vec![b"toggle-position"],
            Action::TogglePosition,
            ActionKind::Mode,
        ),
        (vec![b"top-line"], Action::TopLine, ActionKind::NeedsPane),
    ]
}

#[test]
fn command_table_has_99_unique_sorted_entries_matching_tmux_lookup() {
    assert_eq!(COMMAND_TABLE.len(), COMMAND_COUNT);
    assert_eq!(COMMAND_TABLE.len(), 99);
    for pair in COMMAND_TABLE.windows(2) {
        assert!(
            pair[0].name < pair[1].name,
            "{:?} not strictly before {:?}",
            String::from_utf8_lossy(pair[0].name),
            String::from_utf8_lossy(pair[1].name),
        );
    }
    let names: BTreeSet<&[u8]> = COMMAND_TABLE.iter().map(|entry| entry.name).collect();
    assert_eq!(names.len(), 99);
    for entry in &COMMAND_TABLE {
        assert_eq!(lookup(entry.name), Some(entry));
    }
    assert_eq!(lookup(b""), None);
    assert_eq!(lookup(b"canc"), None);

    let copy_pipe_no_clear = lookup(b"copy-pipe-no-clear").unwrap();
    assert_eq!(
        copy_pipe_no_clear.args,
        ArgsTemplate {
            flags: b"CP",
            min_args: 0,
            max_args: 2,
        }
    );
    assert!(!copy_pipe_no_clear.read_only);
    assert_eq!(copy_pipe_no_clear.clear, ClearPolicy::Never);

    let next_prompt = lookup(b"next-prompt").unwrap();
    assert_eq!(
        next_prompt.args,
        ArgsTemplate {
            flags: b"o",
            min_args: 0,
            max_args: 0,
        }
    );
    assert!(next_prompt.read_only);
    assert_eq!(next_prompt.clear, ClearPolicy::Always);

    let scroll_to_mouse = lookup(b"scroll-to-mouse").unwrap();
    assert_eq!(
        scroll_to_mouse.args,
        ArgsTemplate {
            flags: b"e",
            min_args: 0,
            max_args: 0,
        }
    );
    assert!(scroll_to_mouse.read_only);
    assert_eq!(scroll_to_mouse.clear, ClearPolicy::EmacsOnly);

    let selection_mode = lookup(b"selection-mode").unwrap();
    assert!(!selection_mode.read_only);
    assert_eq!(selection_mode.clear, ClearPolicy::Always);

    let scroll_exit_on = lookup(b"scroll-exit-on").unwrap();
    assert!(!scroll_exit_on.read_only);
    assert_eq!(scroll_exit_on.clear, ClearPolicy::Always);
}

#[test]
fn every_one_of_the_99_commands_decodes_to_its_own_variant_and_kind() {
    let cases = minimal_command_cases();
    assert_eq!(cases.len(), 99);

    let mut seen_ids = BTreeSet::new();
    let mut mode_count = 0u32;
    let mut pane_count = 0u32;

    for (args, expected_action, expected_kind) in cases {
        let entry = lookup(args[0]).unwrap();
        let decoded = decode_literal(&args).unwrap();
        assert_eq!(
            decoded,
            Decoded {
                entry,
                action: expected_action,
            }
        );
        assert_eq!(decoded.action.kind(), expected_kind);
        match expected_kind {
            ActionKind::Mode => mode_count += 1,
            ActionKind::NeedsPane => pane_count += 1,
        }
        assert!(seen_ids.insert(entry.name));
    }

    assert_eq!(seen_ids.len(), 99);
    assert_eq!(mode_count, 12);
    assert_eq!(pane_count, 87);
}

#[test]
fn decodes_typed_arguments_and_flags() {
    let decoded = decode_literal(&[b"copy-selection", b"-CP", b"buf"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::CopySelection(CopyArgs {
            set_paste: false,
            set_clipboard: false,
            prefix: Some(b"buf".to_vec()),
        })
    );

    let decoded = decode_literal(&[b"copy-selection", b"-C", b"--", b"-P"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::CopySelection(CopyArgs {
            set_paste: true,
            set_clipboard: false,
            prefix: Some(b"-P".to_vec()),
        })
    );

    let decoded = decode_literal(&[b"copy-selection", b""]).unwrap();
    assert_eq!(
        decoded.action,
        Action::CopySelection(CopyArgs {
            set_paste: true,
            set_clipboard: true,
            prefix: Some(Vec::new()),
        })
    );

    let decoded = decode_literal(&[b"copy-pipe-and-cancel", b"-P", b"pbcopy", b"clip"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::CopyPipeAndCancel(CopyPipeArgs {
            set_paste: false,
            set_clipboard: true,
            command: Some(b"pbcopy".to_vec()),
            prefix: Some(b"clip".to_vec()),
        })
    );

    let decoded = decode_literal(&[b"copy-pipe", b"", b"clip"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::CopyPipe(CopyPipeArgs {
            set_paste: true,
            set_clipboard: true,
            command: None,
            prefix: Some(b"clip".to_vec()),
        })
    );

    let decoded = decode_literal(&[b"pipe", b"cat"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::Pipe(PipeArgs {
            command: Some(b"cat".to_vec()),
        })
    );

    let decoded = decode_literal(&[b"jump-forward", "éx".as_bytes()]).unwrap();
    let Action::JumpForward {
        character: Some(ch),
    } = decoded.action
    else {
        panic!("expected JumpForward with character");
    };
    assert_eq!(ch.as_bytes(), "é".as_bytes());

    let decoded = decode_literal(&[b"jump-backward", b"-"]).unwrap();
    let Action::JumpBackward {
        character: Some(ch),
    } = decoded.action
    else {
        panic!("expected JumpBackward with '-'");
    };
    assert_eq!(ch.as_bytes(), b"-");

    let decoded = decode_literal(&[b"jump-to-forward", b"\xffz"]).unwrap();
    let Action::JumpToForward {
        character: Some(ch),
    } = decoded.action
    else {
        panic!("expected JumpToForward with raw byte");
    };
    assert_eq!(ch.as_bytes(), b"\xff");

    let decoded = decode_literal(&[b"goto-line", b"--", b"-1"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::GotoLine {
            text: b"-1".to_vec(),
        }
    );

    let decoded = decode_literal(&[b"next-prompt", b"-o"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::NextPrompt {
            target: PromptTarget::Output,
        }
    );

    let decoded = decode_literal(&[b"previous-prompt", b"-oo"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::PreviousPrompt {
            target: PromptTarget::Output,
        }
    );

    let decoded = decode_literal(&[b"scroll-to-mouse", b"-e"]).unwrap();
    assert_eq!(decoded.action, Action::ScrollToMouse { scroll_exit: true });

    let decoded = decode_literal(&[b"search-forward", b"needle"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::SearchForward {
            text: Some(SearchText {
                bytes: b"needle".to_vec(),
                expansion: FormatExpansion::Literal,
            }),
        }
    );

    let decoded = decode_literal(&[b"search-backward-incremental", b"--", b"-needle"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::SearchBackwardIncremental(IncrementalSearch {
            prefix: IncrementalPrefix::Backward,
            text: b"needle".to_vec(),
        })
    );

    let decoded = decode_literal(&[b"search-forward-incremental", b"+needle"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::SearchForwardIncremental(IncrementalSearch {
            prefix: IncrementalPrefix::Forward,
            text: b"needle".to_vec(),
        })
    );

    let decoded = decode_literal(&[b"selection-mode", b"W"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::SelectionMode {
            mode: Some(SelectionMode::Word),
        }
    );

    let decoded = decode_literal(&[b"selection-mode", b"LINE"]).unwrap();
    assert_eq!(
        decoded.action,
        Action::SelectionMode {
            mode: Some(SelectionMode::Line),
        }
    );
}

#[test]
fn argument_errors_for_copy_pipe_goto_line_and_next_prompt() {
    let err = decode_literal(&[]).unwrap_err();
    assert_eq!(err, DecodeError::MissingCommand);
    assert_eq!(err.to_string(), "no command");

    let err = decode_literal(&[b"bogus"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::UnknownCommand {
            name: b"bogus".to_vec(),
        }
    );
    assert_eq!(err.to_string(), "unknown command: bogus");

    let err = decode_literal(&[b"canc"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::UnknownCommand {
            name: b"canc".to_vec(),
        }
    );

    let err = decode_literal(&[b"copy-pipe", b"-z"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::UnknownFlag {
            command: b"copy-pipe",
            flag: b'z',
        }
    );
    assert_eq!(err.to_string(), "command copy-pipe: unknown flag -z");

    let err = decode_literal(&[b"copy-pipe", b"-!"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::InvalidFlag {
            command: b"copy-pipe",
            flag: b'!',
        }
    );
    assert_eq!(err.to_string(), "command copy-pipe: invalid flag -!");

    let err = decode_literal(&[b"copy-pipe", b"-?"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::HelpFlag {
            command: b"copy-pipe",
        }
    );
    assert_eq!(err.to_string(), "usage: copy-pipe");

    let err = decode_literal(&[b"copy-pipe", b"cmd", b"prefix", b"extra"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::TooManyArguments {
            command: b"copy-pipe",
            max: 2,
            actual: 3,
        }
    );
    assert_eq!(
        err.to_string(),
        "command copy-pipe: too many arguments (need at most 2)"
    );

    let err = decode_literal(&[b"goto-line"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::TooFewArguments {
            command: b"goto-line",
            min: 1,
            actual: 0,
        }
    );
    assert_eq!(
        err.to_string(),
        "command goto-line: too few arguments (need at least 1)"
    );

    let err = decode_literal(&[b"goto-line", b"1", b"2"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::TooManyArguments {
            command: b"goto-line",
            max: 1,
            actual: 2,
        }
    );

    let err = decode_literal(&[b"goto-line", b"-1"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::UnknownFlag {
            command: b"goto-line",
            flag: b'1',
        }
    );

    let err = decode_literal(&[b"next-prompt", b"-x"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::UnknownFlag {
            command: b"next-prompt",
            flag: b'x',
        }
    );

    let err = decode_literal(&[b"next-prompt", b"extra"]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::TooManyArguments {
            command: b"next-prompt",
            max: 0,
            actual: 1,
        }
    );

    let too_many = vec![b"cancel".as_slice(); ARGUMENTS_MAX as usize + 1];
    let err = decode_literal(&too_many).unwrap_err();
    assert_eq!(
        err,
        DecodeError::TooManyRawArguments {
            actual: u64::from(ARGUMENTS_MAX) + 1,
            max: ARGUMENTS_MAX,
        }
    );

    let oversize = vec![b'a'; COMMAND_BYTES_MAX as usize];
    let err = decode_literal(&[b"goto-line", oversize.as_slice()]).unwrap_err();
    assert_eq!(
        err,
        DecodeError::CommandTooLong {
            actual: u64::from(COMMAND_BYTES_MAX) + 9,
            max: COMMAND_BYTES_MAX,
        }
    );
}

#[test]
fn tmux_silently_ignores_bad_selection_mode_empty_jump_search_pipe_and_non_numeric_goto_line() {
    assert_eq!(
        decode_literal(&[b"selection-mode", b"bogus"])
            .unwrap()
            .action,
        Action::SelectionMode { mode: None }
    );
    assert_eq!(
        decode_literal(&[b"selection-mode", b""]).unwrap().action,
        Action::SelectionMode { mode: None }
    );
    assert_eq!(
        decode_literal(&[b"jump-forward", b""]).unwrap().action,
        Action::JumpForward { character: None }
    );
    assert_eq!(
        decode_literal(&[b"jump-backward", b"xyz"]).unwrap().action,
        Action::JumpBackward {
            character: JumpChar::from_first_char(b"x"),
        }
    );
    assert_eq!(
        decode_literal(&[b"goto-line", b""]).unwrap().action,
        Action::GotoLine { text: Vec::new() }
    );
    assert_eq!(
        decode_literal(&[b"goto-line", b"abc"]).unwrap().action,
        Action::GotoLine {
            text: b"abc".to_vec(),
        }
    );
    assert_eq!(
        decode_literal(&[b"search-forward", b""]).unwrap().action,
        Action::SearchForward { text: None }
    );
    assert_eq!(
        decode_literal(&[b"search-backward-text", b""])
            .unwrap()
            .action,
        Action::SearchBackwardText { text: None }
    );
    assert_eq!(
        decode_literal(&[b"search-forward-incremental", b"xfoo"])
            .unwrap()
            .action,
        Action::SearchForwardIncremental(IncrementalSearch {
            prefix: IncrementalPrefix::Other(b'x'),
            text: b"foo".to_vec(),
        })
    );
    assert_eq!(
        decode_literal(&[b"pipe", b""]).unwrap().action,
        Action::Pipe(PipeArgs { command: None })
    );
}

#[test]
fn settings_apply_handles_every_mode_action_and_skips_pane_actions() {
    let mut settings = Settings::new();
    assert_eq!(settings.key_table(), b"copy-mode");
    settings.mode_keys = ModeKeys::Vi;
    assert_eq!(settings.key_table(), b"copy-mode-vi");

    assert_eq!(
        settings.apply(&Action::Cancel),
        Some(SettingsChange::Exited)
    );

    assert_eq!(
        settings.apply(&Action::ScrollExitOff),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        settings.apply(&Action::ScrollExitOn),
        Some(SettingsChange::ScrollExit(true))
    );
    assert!(settings.scroll_exit);
    assert_eq!(
        settings.apply(&Action::ScrollExitOn),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        settings.apply(&Action::ScrollExitToggle),
        Some(SettingsChange::ScrollExit(false))
    );
    assert!(!settings.scroll_exit);

    assert_eq!(
        settings.apply(&Action::RefreshOff),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        settings.apply(&Action::RefreshOn),
        Some(SettingsChange::Refresh(true))
    );
    assert!(settings.refresh_active);
    assert_eq!(
        settings.apply(&Action::RefreshToggle),
        Some(SettingsChange::Refresh(false))
    );
    assert!(!settings.refresh_active);

    let mut view_settings = Settings::view();
    assert_eq!(
        view_settings.apply(&Action::RefreshOn),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        view_settings.apply(&Action::RefreshToggle),
        Some(SettingsChange::Unchanged)
    );
    assert!(!view_settings.refresh_active);

    let mut other_pane = Settings::new();
    other_pane.source = CopySource::OtherPane;
    assert_eq!(
        other_pane.apply(&Action::RefreshOn),
        Some(SettingsChange::Unchanged)
    );

    assert!(!settings.line_numbers_active());
    assert_eq!(
        settings.apply(&Action::LineNumbersOff),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::Off,
            effective: LineNumberMode::Off,
        })
    );
    assert_eq!(
        settings.apply(&Action::LineNumbersOff),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        settings.apply(&Action::LineNumbersOn),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::ForcedDefault,
            effective: LineNumberMode::Default,
        })
    );
    assert!(settings.line_numbers_active());
    assert_eq!(
        settings.apply(&Action::LineNumbersOn),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        settings.apply(&Action::LineNumbersToggle),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::Off,
            effective: LineNumberMode::Off,
        })
    );
    assert_eq!(
        settings.apply(&Action::LineNumbersToggle),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::ForcedDefault,
            effective: LineNumberMode::Default,
        })
    );

    let mut abs_numbers = Settings::new();
    abs_numbers.line_numbers_option = LineNumberMode::Absolute;
    assert_eq!(
        abs_numbers.effective_line_numbers(),
        LineNumberMode::Absolute
    );
    assert_eq!(
        abs_numbers.apply(&Action::LineNumbersOn),
        Some(SettingsChange::Unchanged)
    );
    assert_eq!(
        abs_numbers.apply(&Action::LineNumbersToggle),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::Off,
            effective: LineNumberMode::Off,
        })
    );
    assert_eq!(
        abs_numbers.apply(&Action::LineNumbersToggle),
        Some(SettingsChange::LineNumbers {
            state: LineNumbers::FromOption,
            effective: LineNumberMode::Absolute,
        })
    );

    assert_eq!(
        settings.apply(&Action::TogglePosition),
        Some(SettingsChange::HidePosition(true))
    );
    assert!(settings.hide_position);
    assert_eq!(
        settings.apply(&Action::TogglePosition),
        Some(SettingsChange::HidePosition(false))
    );
    assert!(!settings.hide_position);

    settings.cursor_drag = CursorDrag::EndSelection;
    settings.line_selection = LineSelection::LeftRight;
    settings.selection_mode = SelectionMode::Word;
    assert_eq!(
        settings.apply(&Action::StopSelection),
        Some(SettingsChange::SelectionStopped {
            previous_drag: CursorDrag::EndSelection,
            previous_line_selection: LineSelection::LeftRight,
            previous_mode: SelectionMode::Word,
        })
    );
    assert_eq!(settings.cursor_drag, CursorDrag::None);
    assert_eq!(settings.line_selection, LineSelection::None);
    assert_eq!(settings.selection_mode, SelectionMode::Char);
    assert_eq!(
        settings.apply(&Action::StopSelection),
        Some(SettingsChange::Unchanged)
    );

    let snapshot = settings.clone();
    for (_, action, kind) in minimal_command_cases() {
        if matches!(kind, ActionKind::NeedsPane) {
            assert_eq!(settings.apply(&action), None);
        }
    }
    assert_eq!(settings, snapshot);
}

#[test]
fn search_commands_carry_format_expansion_flag_and_other_commands_ignore_it() {
    let expected_expand = Some(SearchText {
        bytes: b"#{pane_id}".to_vec(),
        expansion: FormatExpansion::Expand,
    });
    let expected_literal = Some(SearchText {
        bytes: b"#{pane_id}".to_vec(),
        expansion: FormatExpansion::Literal,
    });

    assert_eq!(
        decode(&[b"search-forward", b"#{pane_id}"], FormatExpansion::Expand),
        DecodeOutcome {
            result: Ok(Decoded {
                entry: lookup(b"search-forward").unwrap(),
                action: Action::SearchForward {
                    text: expected_expand.clone(),
                },
            }),
            fix: None,
        }
    );
    assert_eq!(
        decode(
            &[b"search-backward", b"#{pane_id}"],
            FormatExpansion::Expand
        )
        .result
        .unwrap()
        .action,
        Action::SearchBackward {
            text: expected_expand.clone(),
        }
    );
    assert_eq!(
        decode(
            &[b"search-forward-text", b"#{pane_id}"],
            FormatExpansion::Expand
        )
        .result
        .unwrap()
        .action,
        Action::SearchForwardText {
            text: expected_expand.clone(),
        }
    );
    assert_eq!(
        decode(
            &[b"search-backward-text", b"#{pane_id}"],
            FormatExpansion::Expand
        )
        .result
        .unwrap()
        .action,
        Action::SearchBackwardText {
            text: expected_expand,
        }
    );

    assert_eq!(
        decode(
            &[b"search-forward", b"#{pane_id}"],
            FormatExpansion::Literal
        )
        .result
        .unwrap()
        .action,
        Action::SearchForward {
            text: expected_literal,
        }
    );
    assert_eq!(
        decode(&[b"search-forward"], FormatExpansion::Expand)
            .result
            .unwrap()
            .action,
        Action::SearchForward { text: None }
    );
    assert_eq!(
        decode(&[b"search-forward", b""], FormatExpansion::Expand)
            .result
            .unwrap()
            .action,
        Action::SearchForward { text: None }
    );

    assert_eq!(
        decode(
            &[b"search-forward-incremental", b"=#{pane_id}"],
            FormatExpansion::Expand
        )
        .result
        .unwrap()
        .action,
        decode(
            &[b"search-forward-incremental", b"=#{pane_id}"],
            FormatExpansion::Literal
        )
        .result
        .unwrap()
        .action,
    );
    assert_eq!(
        decode(
            &[b"copy-selection", b"#{session_name}"],
            FormatExpansion::Expand
        )
        .result
        .unwrap()
        .action,
        decode(
            &[b"copy-selection", b"#{session_name}"],
            FormatExpansion::Literal
        )
        .result
        .unwrap()
        .action,
    );
    assert_eq!(
        decode(&[b"goto-line", b"#{pane_height}"], FormatExpansion::Expand)
            .result
            .unwrap()
            .action,
        decode(&[b"goto-line", b"#{pane_height}"], FormatExpansion::Literal)
            .result
            .unwrap()
            .action,
    );
}

#[test]
fn set_mark_selection_mode_and_rectangle_commands_need_pane() {
    let mut settings = Settings::new();
    settings.line_selection = LineSelection::LeftRight;
    let snapshot = settings.clone();

    let moved = [
        Action::SetMark,
        Action::SelectionMode {
            mode: Some(SelectionMode::Char),
        },
        Action::SelectionMode {
            mode: Some(SelectionMode::Word),
        },
        Action::SelectionMode {
            mode: Some(SelectionMode::Line),
        },
        Action::RectangleOff,
        Action::RectangleOn,
        Action::RectangleToggle,
    ];
    for action in moved {
        assert_eq!(action.kind(), ActionKind::NeedsPane);
        assert_eq!(settings.apply(&action), None);
    }
    assert_eq!(settings, snapshot);

    let staying = [
        Action::Cancel,
        Action::LineNumbersOff,
        Action::LineNumbersOn,
        Action::LineNumbersToggle,
        Action::RefreshOff,
        Action::RefreshOn,
        Action::RefreshToggle,
        Action::ScrollExitOff,
        Action::ScrollExitOn,
        Action::ScrollExitToggle,
        Action::StopSelection,
        Action::TogglePosition,
    ];
    for action in staying {
        assert_eq!(action.kind(), ActionKind::Mode);
    }
}

#[test]
fn incremental_search_rejects_empty_argument_with_fix() {
    let forward = decode(
        &[b"search-forward-incremental", b""],
        FormatExpansion::Literal,
    );
    assert_eq!(
        forward,
        DecodeOutcome {
            result: Err(DecodeError::EmptyIncrementalArgument {
                command: b"search-forward-incremental",
            }),
            fix: Some(Fix::IncrementalEmptyArgument),
        }
    );
    assert_eq!(
        forward.fix.unwrap().quirk_id(),
        "modes.copy-incremental-empty-argument"
    );
    assert_eq!(
        forward.result.unwrap_err().to_string(),
        "command search-forward-incremental: empty incremental search argument"
    );

    let backward = decode(
        &[b"search-backward-incremental", b""],
        FormatExpansion::Expand,
    );
    assert_eq!(
        backward,
        DecodeOutcome {
            result: Err(DecodeError::EmptyIncrementalArgument {
                command: b"search-backward-incremental",
            }),
            fix: Some(Fix::IncrementalEmptyArgument),
        }
    );
    assert_eq!(
        backward.fix.unwrap().quirk_id(),
        "modes.copy-incremental-empty-argument"
    );
    assert_eq!(
        backward.result.unwrap_err().to_string(),
        "command search-backward-incremental: empty incremental search argument"
    );

    let prefix_only = decode(
        &[b"search-forward-incremental", b"="],
        FormatExpansion::Literal,
    );
    assert_eq!(
        prefix_only,
        DecodeOutcome {
            result: Ok(Decoded {
                entry: lookup(b"search-forward-incremental").unwrap(),
                action: Action::SearchForwardIncremental(IncrementalSearch {
                    prefix: IncrementalPrefix::Current,
                    text: Vec::new(),
                }),
            }),
            fix: None,
        }
    );
}
