use multiplexer_modes::prompt::{
    COMPLETION_CANDIDATES_MAX, CommandPromptSequence, ConfirmOutcome, ConfirmPrompt,
    DEFAULT_HISTORY_LIMIT, DEFAULT_WORD_SEPARATORS, DISPLAY_PANES_MAX, DefaultConfirm,
    DisplayPanes, DisplayPanesKeys, DisplayPanesOutcome, HISTORY_ENTRIES_MAX, KeyMode, KeyOutcome,
    LABEL_BYTES_MAX, LimitKind, PROMPT_BYTES_MAX, PROMPT_STEPS_MAX, Prompt, PromptConfig,
    PromptError, PromptFlags, PromptHistory, PromptMode, PromptSplit, PromptStep, PromptType,
    SequenceOutcome, TEMPLATE_BYTES_MAX, WORD_SEPARATORS_BYTES_MAX, build_prompt_steps,
    expand_template, format_key, pane_display_key, parse_key, unicode_key,
};
use multiplexer_text::key::{KeyCode, MASK_KEY, META};

fn key(name: &[u8]) -> KeyCode {
    parse_key(name).unwrap()
}

fn new_prompt(
    label: &[u8],
    initial: &[u8],
    key_mode: KeyMode,
    prompt_type: PromptType,
    flags: PromptFlags,
) -> Prompt {
    Prompt::try_new(&PromptConfig {
        label,
        initial,
        key_mode,
        prompt_type,
        flags,
        word_separators: DEFAULT_WORD_SEPARATORS,
    })
    .unwrap()
}

#[test]
fn render_trims_scrolls_and_displays_controls_quote_and_completion() {
    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    let mut prompt = new_prompt(
        b":",
        b"abcdefgh",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );

    let wide = prompt.render(10);
    assert_eq!(wide.bytes, b":abcdefgh");
    assert_eq!(wide.cursor_column, 9);
    assert_eq!(wide.completion_start, None);

    let scrolled = prompt.render(6);
    assert_eq!(scrolled.bytes, b":efgh");
    assert_eq!(scrolled.cursor_column, 5);

    let zero = prompt.render(0);
    assert_eq!(zero.bytes, b"");
    assert_eq!(zero.cursor_column, 0);

    let label_only = prompt.render(1);
    assert_eq!(label_only.bytes, b":");
    assert_eq!(label_only.cursor_column, 1);

    let mut cjk = new_prompt(
        b":",
        "a\u{4e2d}b".as_bytes(),
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );
    let _ = cjk.handle_key(key(b"Home"), &mut history, None);
    let clip_wide = cjk.render(3);
    assert_eq!(clip_wide.bytes, b":a");
    assert_eq!(clip_wide.cursor_column, 1);

    let _ = prompt.handle_key(key(b"C-u"), &mut history, None);
    let _ = prompt.handle_key(key(b"a"), &mut history, None);
    let _ = prompt.handle_key(key(b"C-v"), &mut history, None);
    let quoting = prompt.render(10);
    assert_eq!(quoting.bytes, b":a^");
    assert_eq!(quoting.cursor_column, 2);

    let _ = prompt.handle_key(key(b"C-g"), &mut history, None);
    let _ = prompt.handle_key(key(b"b"), &mut history, None);
    let ctrl = prompt.render(10);
    assert_eq!(ctrl.bytes, b":a^Gb");
    assert_eq!(ctrl.cursor_column, 5);
}

#[test]
fn completion_state_machine_and_click_selection() {
    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    let mut prompt = new_prompt(
        b":",
        b"set-",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );

    let KeyOutcome::Complete(request) = prompt.handle_key(key(b"Tab"), &mut history, None) else {
        panic!("expected completion request");
    };
    assert_eq!(request.word(), b"set-");

    let outcome = prompt.finish_completion(&[b"set-option", b"set-environment", b"set-option"]);
    assert_eq!(outcome, KeyOutcome::Changed);
    assert_eq!(prompt.text_bytes(), b"set-");
    assert_eq!(
        prompt.completions(),
        &[b"set-environment".to_vec(), b"set-option".to_vec()]
    );
    assert_eq!(
        prompt.completion_display(),
        Some(b" set-environment set-option".as_slice())
    );

    let rendered = prompt.render(24);
    assert_eq!(rendered.bytes, b":set- set-environment se");
    assert_eq!(rendered.cursor_column, 5);
    assert_eq!(rendered.completion_start, Some(5));

    let click_hit = prompt.click(6, 35);
    assert_eq!(click_hit, KeyOutcome::Changed);
    assert_eq!(prompt.text_bytes(), b"set-environment ");
    assert_eq!(prompt.cursor(), 16);
    assert!(prompt.completions().is_empty());

    let _ = prompt.handle_key(key(b"C-u"), &mut history, None);
    for ch in b"set-o" {
        let _ = prompt.handle_key(KeyCode::from_raw(u64::from(*ch)), &mut history, None);
    }
    let KeyOutcome::Complete(req2) = prompt.handle_key(key(b"Tab"), &mut history, None) else {
        panic!("expected second completion request");
    };
    assert_eq!(req2.word(), b"set-o");
    assert_eq!(
        prompt.finish_completion(&[b"set-option"]),
        KeyOutcome::Changed
    );
    assert_eq!(prompt.text_bytes(), b"set-option ");

    let _ = prompt.handle_key(key(b"C-u"), &mut history, None);
    for ch in b"set-h" {
        let _ = prompt.handle_key(KeyCode::from_raw(u64::from(*ch)), &mut history, None);
    }
    let KeyOutcome::Complete(_) = prompt.handle_key(key(b"Tab"), &mut history, None) else {
        panic!("expected prefix completion request");
    };
    assert_eq!(
        prompt.finish_completion(&[b"set-hook", b"set-hook-alt"]),
        KeyOutcome::Changed
    );
    assert_eq!(prompt.text_bytes(), b"set-hook");
    assert!(prompt.completions().is_empty());

    let mut search = new_prompt(
        b"(search) ",
        b"new-",
        KeyMode::Emacs,
        PromptType::Search,
        PromptFlags::EMPTY,
    );
    assert_eq!(
        search.handle_key(key(b"Tab"), &mut history, None),
        KeyOutcome::Unchanged
    );
}

#[test]
fn history_limits_dedup_show_and_clear() {
    let mut history = PromptHistory::try_new(3).unwrap();
    history.add(PromptType::Command, b"one").unwrap();
    history.add(PromptType::Command, b"one").unwrap();
    history.add(PromptType::Command, b"two").unwrap();
    history.add(PromptType::Command, b"one").unwrap();
    history.add(PromptType::Command, b"three").unwrap();
    assert_eq!(
        history.entries(PromptType::Command),
        &[b"two".to_vec(), b"one".to_vec(), b"three".to_vec()]
    );

    history.add(PromptType::Search, b"needle").unwrap();

    let mut shown = Vec::new();
    history.format_show(None, &mut shown);
    assert_eq!(
        shown,
        b"History for command:\n\n1: two\n2: one\n3: three\n\nHistory for search:\n\n1: needle\n\n"
    );

    history.set_limit(1).unwrap();
    history.add(PromptType::Command, b"three").unwrap();
    assert_eq!(history.entries(PromptType::Command), &[b"three".to_vec()]);

    history.set_limit(0).unwrap();
    history.add(PromptType::Command, b"four").unwrap();
    assert!(history.is_empty(PromptType::Command));

    history.clear(Some(PromptType::Search));
    assert!(history.is_empty(PromptType::Search));

    shown.clear();
    history.format_show(Some(PromptType::Search), &mut shown);
    assert_eq!(shown, b"History for search:\n\n\n");
}

#[test]
fn template_quoting_and_multi_step_building() {
    let steps = build_prompt_steps(
        Some(b"first,second"),
        Some(b"init1"),
        Some(b"set -g @x '%1/%2'"),
        PromptSplit::Comma,
    )
    .unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].label, b"first ");
    assert_eq!(steps[0].initial, b"init1");
    assert_eq!(steps[1].label, b"second ");
    assert_eq!(steps[1].initial, b"");

    let default_steps =
        build_prompt_steps(None, None, Some(b"rename-window %%"), PromptSplit::Comma).unwrap();
    assert_eq!(default_steps.len(), 1);
    assert_eq!(default_steps[0].label, b"(rename-window) ");

    let colon_steps = build_prompt_steps(None, None, None, PromptSplit::Comma).unwrap();
    assert_eq!(colon_steps[0].label, b":");

    let literal_steps =
        build_prompt_steps(Some(b"a,b"), Some(b"1,2"), None, PromptSplit::Literal).unwrap();
    assert_eq!(literal_steps.len(), 1);
    assert_eq!(literal_steps[0].label, b"a,b");
    assert_eq!(literal_steps[0].initial, b"1,2");

    assert_eq!(
        expand_template(b"cmd '%%' '%%'", &[b"a'b", b"c'd"]).unwrap(),
        b"cmd 'a'\\''b' 'c'\\''d'"
    );
    assert_eq!(
        expand_template(b"cmd \"%%%\" %2% %1", &[b"a\"\\$;~", b"x$y"]).unwrap(),
        b"cmd \"a\\\"\\\\\\$\\;\\~\" x\\$y a\"\\$;~"
    );
    assert_eq!(
        expand_template(b"%1 %1 %2", &[b"%2", b"Z"]).unwrap(),
        b"Z Z Z"
    );
}

#[test]
fn confirm_before_validation_and_keys() {
    assert_eq!(
        ConfirmPrompt::try_new(Some(b""), DefaultConfirm::No, None, b"kill-pane"),
        Err(PromptError::InvalidConfirmKey)
    );
    assert_eq!(
        ConfirmPrompt::try_new(Some(b"yy"), DefaultConfirm::No, None, b"kill-pane"),
        Err(PromptError::InvalidConfirmKey)
    );
    assert_eq!(
        ConfirmPrompt::try_new(Some(b"\x1f"), DefaultConfirm::No, None, b"kill-pane"),
        Err(PromptError::InvalidConfirmKey)
    );
    assert_eq!(
        ConfirmPrompt::try_new(Some(b"\x7f"), DefaultConfirm::No, None, b"kill-pane"),
        Err(PromptError::InvalidConfirmKey)
    );

    let mut prompt = ConfirmPrompt::try_new(None, DefaultConfirm::No, None, b"kill-pane").unwrap();
    assert_eq!(prompt.prompt().label(), b"Confirm 'kill-pane'? (y/n) ");
    assert_eq!(prompt.handle_key(key(b"Up")), ConfirmOutcome::Pending);
    assert_eq!(prompt.handle_key(key(b"Enter")), ConfirmOutcome::Declined);

    let mut default_yes =
        ConfirmPrompt::try_new(Some(b"k"), DefaultConfirm::Yes, Some(b"sure?"), b"kill").unwrap();
    assert_eq!(default_yes.prompt().label(), b"sure? ");
    assert_eq!(
        default_yes.handle_key(key(b"KPEnter")),
        ConfirmOutcome::Confirmed
    );

    let mut meta_confirm =
        ConfirmPrompt::try_new(Some(b"k"), DefaultConfirm::No, None, b"kill").unwrap();
    assert_eq!(
        meta_confirm.handle_key(KeyCode::from_raw(u64::from(b'k') | META)),
        ConfirmOutcome::Confirmed
    );
}

#[test]
fn display_panes_selection_base_index_and_letters() {
    assert_eq!(pane_display_key(0), Some(b'0'));
    assert_eq!(pane_display_key(9), Some(b'9'));
    assert_eq!(pane_display_key(10), Some(b'a'));
    assert_eq!(pane_display_key(34), Some(b'y'));
    assert_eq!(pane_display_key(35), None);

    let panes = DisplayPanes::try_new(36, 0, DisplayPanesKeys::Accept).unwrap();
    assert_eq!(
        panes.handle_key(key(b"0")),
        DisplayPanesOutcome::Selected {
            position: 0,
            pane_index: 0,
        }
    );
    assert_eq!(
        panes.handle_key(key(b"a")),
        DisplayPanesOutcome::Selected {
            position: 10,
            pane_index: 10,
        }
    );
    assert_eq!(
        panes.handle_key(key(b"z")),
        DisplayPanesOutcome::Selected {
            position: 35,
            pane_index: 35,
        }
    );
    assert_eq!(panes.handle_key(key(b"q")), DisplayPanesOutcome::Cancelled);
    assert_eq!(
        panes.handle_key(key(b"Escape")),
        DisplayPanesOutcome::Cancelled
    );

    let one_based = DisplayPanes::try_new(10, 1, DisplayPanesKeys::Accept).unwrap();
    assert_eq!(
        one_based.handle_key(key(b"0")),
        DisplayPanesOutcome::Cancelled
    );
    assert_eq!(
        one_based.handle_key(key(b"1")),
        DisplayPanesOutcome::Selected {
            position: 0,
            pane_index: 1,
        }
    );
    assert_eq!(
        one_based.handle_key(key(b"a")),
        DisplayPanesOutcome::Selected {
            position: 9,
            pane_index: 10,
        }
    );
    assert_eq!(
        one_based.handle_key(key(b"b")),
        DisplayPanesOutcome::Cancelled
    );

    let ignored = DisplayPanes::try_new(4, 0, DisplayPanesKeys::Ignore).unwrap();
    assert_eq!(ignored.handle_key(key(b"1")), DisplayPanesOutcome::Ignored);
    assert_eq!(
        ignored.handle_key(key(b"q")),
        DisplayPanesOutcome::Cancelled
    );
}

#[test]
fn named_limits_and_panic_free_key_sweep() {
    assert_eq!(
        PromptHistory::try_new(HISTORY_ENTRIES_MAX + 1),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::HistoryEntries,
            value: HISTORY_ENTRIES_MAX + 1,
            max: HISTORY_ENTRIES_MAX,
        })
    );
    assert_eq!(
        DisplayPanes::try_new(DISPLAY_PANES_MAX + 1, 0, DisplayPanesKeys::Accept),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::DisplayPanes,
            value: DISPLAY_PANES_MAX + 1,
            max: DISPLAY_PANES_MAX,
        })
    );

    let big_label = vec![b'x'; (LABEL_BYTES_MAX + 1) as usize];
    assert_eq!(
        Prompt::try_new(&PromptConfig {
            label: &big_label,
            initial: b"",
            key_mode: KeyMode::Emacs,
            prompt_type: PromptType::Command,
            flags: PromptFlags::EMPTY,
            word_separators: DEFAULT_WORD_SEPARATORS,
        }),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::LabelBytes,
            value: LABEL_BYTES_MAX + 1,
            max: LABEL_BYTES_MAX,
        })
    );

    let big_ws = vec![b'/'; (WORD_SEPARATORS_BYTES_MAX + 1) as usize];
    assert_eq!(
        Prompt::try_new(&PromptConfig {
            label: b":",
            initial: b"",
            key_mode: KeyMode::Emacs,
            prompt_type: PromptType::Command,
            flags: PromptFlags::EMPTY,
            word_separators: &big_ws,
        }),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::WordSeparatorsBytes,
            value: WORD_SEPARATORS_BYTES_MAX + 1,
            max: WORD_SEPARATORS_BYTES_MAX,
        })
    );

    let full_initial = vec![b'a'; PROMPT_BYTES_MAX as usize];
    let mut full = new_prompt(
        b":",
        &full_initial,
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );
    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    assert_eq!(
        full.handle_key(key(b"b"), &mut history, None),
        KeyOutcome::LimitExceeded
    );
    assert_eq!(full.cells().len(), PROMPT_BYTES_MAX as usize);

    let many_steps = vec![b','; PROMPT_STEPS_MAX as usize];
    assert_eq!(
        build_prompt_steps(Some(&many_steps), None, None, PromptSplit::Comma),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::PromptSteps,
            value: PROMPT_STEPS_MAX + 1,
            max: PROMPT_STEPS_MAX,
        })
    );

    let big_tpl = vec![b'a'; (TEMPLATE_BYTES_MAX + 1) as usize];
    assert_eq!(
        expand_template(&big_tpl, &[b"x"]),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::TemplateBytes,
            value: TEMPLATE_BYTES_MAX + 1,
            max: TEMPLATE_BYTES_MAX,
        })
    );

    let mut comp_prompt = new_prompt(
        b":",
        b"a",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );
    assert!(matches!(
        comp_prompt.handle_key(key(b"Tab"), &mut history, None),
        KeyOutcome::Complete(_)
    ));
    let too_many: Vec<&[u8]> = vec![b"ab"; (COMPLETION_CANDIDATES_MAX + 1) as usize];
    assert_eq!(
        comp_prompt.finish_completion(&too_many),
        KeyOutcome::LimitExceeded
    );

    let mut formatted = Vec::new();
    format_key(unicode_key('\u{4e2d}'), &mut formatted);
    assert_eq!(formatted, "\u{4e2d}".as_bytes());
    formatted.clear();
    format_key(unicode_key('\u{00e9}').with_modifiers(META), &mut formatted);
    assert_eq!(formatted, "M-\u{00e9}".as_bytes());

    let mut sweep = new_prompt(
        b":",
        &[0xff, 0x80, 0xc3, 0x28, b'a'],
        KeyMode::Vi,
        PromptType::Command,
        PromptFlags::EMPTY,
    );
    assert_eq!(sweep.mode(), PromptMode::ViInsert);
    let raw_keys = [
        0u64,
        0x7f,
        0x80,
        0xd800,
        0x11_0000,
        u64::from(u32::MAX),
        MASK_KEY,
        u64::MAX,
        unicode_key('\u{1f600}').raw(),
    ];
    for raw in raw_keys {
        let _ = sweep.handle_key(
            KeyCode::from_raw(raw),
            &mut history,
            Some(&[0xff, 0x01, b'x']),
        );
    }
}

#[test]
fn two_key_prompts_close_without_running_template() {
    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    let steps = build_prompt_steps(Some(b"A,B"), None, Some(b"%1/%2"), PromptSplit::Comma).unwrap();
    let mut seq = CommandPromptSequence::try_new(
        steps,
        Some(b"%1/%2"),
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::KEY,
        DEFAULT_WORD_SEPARATORS,
    )
    .unwrap();
    assert_eq!(
        seq.handle_key(key(b"C-Left"), &mut history, None),
        Ok(SequenceOutcome::Cancelled)
    );
    assert!(seq.is_finished());
    assert!(seq.prompt().is_closed());
    assert!(seq.answers().is_empty());
    assert_eq!(
        seq.handle_key(key(b"M-x"), &mut history, None),
        Err(PromptError::SequenceFinished)
    );

    let single_step =
        build_prompt_steps(Some(b"A"), None, Some(b"%1"), PromptSplit::Comma).unwrap();
    let mut single_seq = CommandPromptSequence::try_new(
        single_step,
        Some(b"%1"),
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::KEY,
        DEFAULT_WORD_SEPARATORS,
    )
    .unwrap();
    assert_eq!(
        single_seq.handle_key(key(b"C-Left"), &mut history, None),
        Ok(SequenceOutcome::Completed {
            answers: vec![b"C-Left".to_vec()],
            command: b"C-Left".to_vec(),
            pass_through: false,
        })
    );

    let num_steps =
        build_prompt_steps(Some(b"A,B"), None, Some(b"%1/%2"), PromptSplit::Comma).unwrap();
    let mut num_seq = CommandPromptSequence::try_new(
        num_steps,
        Some(b"%1/%2"),
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::NUMERIC,
        DEFAULT_WORD_SEPARATORS,
    )
    .unwrap();
    assert_eq!(
        num_seq.handle_key(key(b"5"), &mut history, None),
        Ok(SequenceOutcome::Changed)
    );
    assert_eq!(
        num_seq.handle_key(key(b"x"), &mut history, None),
        Ok(SequenceOutcome::NotHandled)
    );
    assert!(num_seq.is_finished());
    assert!(num_seq.prompt().is_closed());
}

#[test]
fn single_key_ctrl_space_accepts_empty_answer() {
    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    let mut single = new_prompt(
        b":",
        b"",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::SINGLE,
    );
    assert_eq!(
        single.handle_key(key(b"C-Space"), &mut history, None),
        KeyOutcome::Accepted(Vec::new())
    );
    assert!(single.is_closed());

    let mut prefilled = new_prompt(
        b":",
        b"a",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::SINGLE,
    );
    assert_eq!(
        prefilled.handle_key(key(b"C-Space"), &mut history, None),
        KeyOutcome::Cancelled
    );
    assert!(prefilled.is_closed());

    let mut quoted = new_prompt(
        b":",
        b"a",
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
    );
    assert_eq!(
        quoted.handle_key(key(b"C-v"), &mut history, None),
        KeyOutcome::Changed
    );
    assert_eq!(
        quoted.handle_key(key(b"C-Space"), &mut history, None),
        KeyOutcome::Changed
    );
    assert_eq!(
        quoted.handle_key(key(b"b"), &mut history, None),
        KeyOutcome::Changed
    );
    assert_eq!(quoted.render(10).bytes, b":a^@b");
    assert_eq!(
        quoted.handle_key(key(b"Enter"), &mut history, None),
        KeyOutcome::Accepted(b"a".to_vec())
    );
}

#[test]
fn sequence_validates_all_steps_and_refuses_keys_after_finish() {
    let big_label = vec![b'x'; (LABEL_BYTES_MAX + 1) as usize];
    assert_eq!(
        CommandPromptSequence::try_new(
            vec![
                PromptStep {
                    label: b"A ".to_vec(),
                    initial: b"".to_vec(),
                },
                PromptStep {
                    label: big_label,
                    initial: b"".to_vec(),
                },
            ],
            Some(b"%1/%2"),
            KeyMode::Emacs,
            PromptType::Command,
            PromptFlags::EMPTY,
            DEFAULT_WORD_SEPARATORS,
        ),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::LabelBytes,
            value: LABEL_BYTES_MAX + 1,
            max: LABEL_BYTES_MAX,
        })
    );

    let big_initial = vec![b'a'; (PROMPT_BYTES_MAX + 1) as usize];
    assert_eq!(
        CommandPromptSequence::try_new(
            vec![
                PromptStep {
                    label: b"A ".to_vec(),
                    initial: b"".to_vec(),
                },
                PromptStep {
                    label: b"B ".to_vec(),
                    initial: big_initial,
                },
            ],
            Some(b"%1/%2"),
            KeyMode::Emacs,
            PromptType::Command,
            PromptFlags::EMPTY,
            DEFAULT_WORD_SEPARATORS,
        ),
        Err(PromptError::LimitExceeded {
            kind: LimitKind::PromptBytes,
            value: PROMPT_BYTES_MAX + 1,
            max: PROMPT_BYTES_MAX,
        })
    );

    let mut history = PromptHistory::try_new(DEFAULT_HISTORY_LIMIT).unwrap();
    let mut seq = CommandPromptSequence::try_new(
        vec![PromptStep {
            label: b":".to_vec(),
            initial: b"ok".to_vec(),
        }],
        Some(b"%1"),
        KeyMode::Emacs,
        PromptType::Command,
        PromptFlags::EMPTY,
        DEFAULT_WORD_SEPARATORS,
    )
    .unwrap();
    assert_eq!(
        seq.handle_key(key(b"Enter"), &mut history, None),
        Ok(SequenceOutcome::Completed {
            answers: vec![b"ok".to_vec()],
            command: b"ok".to_vec(),
            pass_through: false,
        })
    );
    assert!(seq.is_finished());
    assert_eq!(
        seq.handle_key(key(b"Enter"), &mut history, None),
        Err(PromptError::SequenceFinished)
    );
    assert_eq!(
        seq.finish_completion(&[b"list-sessions"]),
        Err(PromptError::SequenceFinished)
    );
    assert_eq!(seq.answers(), &[b"ok".to_vec()]);
}

#[test]
fn history_limit_reports_recorded_difference_id() {
    let mut at_max = PromptHistory::try_new(HISTORY_ENTRIES_MAX).unwrap();
    assert_eq!(at_max.limit(), 4_096);

    let new_err = PromptHistory::try_new(HISTORY_ENTRIES_MAX + 1).unwrap_err();
    assert_eq!(
        new_err,
        PromptError::LimitExceeded {
            kind: LimitKind::HistoryEntries,
            value: 4_097,
            max: 4_096,
        }
    );
    assert_eq!(
        new_err.quirk_id(),
        Some("limit.modes.prompt-history-entries")
    );
    assert_eq!(
        new_err.to_string(),
        "prompt history entries 4097 exceeds maximum 4096"
    );

    let set_err = at_max.set_limit(HISTORY_ENTRIES_MAX + 1).unwrap_err();
    assert_eq!(set_err, new_err);
    assert_eq!(
        set_err.quirk_id(),
        Some("limit.modes.prompt-history-entries")
    );
    assert_eq!(at_max.limit(), 4_096);

    assert_eq!(LimitKind::PromptBytes.quirk_id(), None);
    assert_eq!(PromptError::SequenceFinished.quirk_id(), None);

    let record = include_str!("../../../conformance/differences-modes.json");
    assert!(record.contains("\"id\": \"limit.modes.prompt-history-entries\""));
    assert!(record.contains("\"error\": \"prompt history entries 4097 exceeds maximum 4096\""));
}
