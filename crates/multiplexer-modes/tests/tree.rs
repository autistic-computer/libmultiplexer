use multiplexer_modes::tree::{
    AfterCommands, CallerRequest, ChooserKind, ClientDetachMode, CustomizeEnvironment,
    CustomizeItem, CustomizeKeyField, CustomizeOption, CustomizeOptionKind, CustomizeRequest,
    CustomizeScope, CustomizeSection, CustomizeTarget, DEPTH_MAX, DrawAsParent, ExpandMarker,
    ExpandState, FILTER_BYTES_MAX, ITEMS_MAX, InitialMark, ItemId, ItemInput, ItemPayload,
    KeyOutcome, PreviewMode, PreviewScroll, PreviewView, PromptAccept, PromptKind, RebuildOutcome,
    Rect, SEARCH_BYTES_MAX, ShortcutKeys, SortDirection, SortKeys, SortOrder, TagPolicy, Tree,
    TreeConfig, TreeError, TreeFix, TreeItem, TreeScope, WINDOW_BUFFER_DEFAULT_COMMAND,
    WINDOW_CLIENT_DEFAULT_COMMAND, WINDOW_CUSTOMIZE_PREVIEW_HEIGHT, WINDOW_SIZE_MAX,
    WINDOW_TREE_DEFAULT_COMMAND, replace_template,
};
use multiplexer_text::key::{FOCUS_IN, KeyCode, KeyParse};

fn key(name: &[u8]) -> KeyCode {
    let KeyParse::Key(code) = KeyCode::parse(name) else {
        panic!("invalid test key {:?}", String::from_utf8_lossy(name));
    };
    code
}

fn default_config(kind: ChooserKind) -> TreeConfig {
    TreeConfig {
        kind,
        command: None,
        sort_order: None,
        sort_direction: SortDirection::Normal,
        filter: None,
        preview: PreviewMode::Normal,
        preview_view: PreviewView::Preview,
        shortcut_keys: ShortcutKeys::Default,
        auto_accept_prompts: PromptAccept::Ask,
        customize_target: None,
        width: 80,
        height: 23,
    }
}

fn simple_buffer(id: u64, name: &[u8], order: u32, size: u64) -> ItemInput {
    ItemInput {
        id: ItemId::new(id),
        parent: None,
        name: name.to_vec(),
        text: Some(b"sample".to_vec()),
        search_text: vec![name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Buffer {
            order,
            size,
            name: name.to_vec(),
        },
        payload: ItemPayload::Buffer {
            name: name.to_vec(),
        },
    }
}

#[test]
fn rejects_cycles_depth_duplicates_and_size_bounds() {
    assert_eq!(
        Tree::try_new(TreeConfig {
            width: WINDOW_SIZE_MAX + 1,
            ..default_config(ChooserKind::Buffer)
        })
        .unwrap_err(),
        TreeError::WindowSizeTooLarge {
            width: WINDOW_SIZE_MAX + 1,
            height: 23,
            max: WINDOW_SIZE_MAX,
        }
    );

    assert_eq!(
        Tree::try_new(TreeConfig {
            filter: Some(vec![b'a'; (FILTER_BYTES_MAX + 1) as usize]),
            ..default_config(ChooserKind::Buffer)
        })
        .unwrap_err(),
        TreeError::FilterTooLong {
            bytes: FILTER_BYTES_MAX + 1,
            max: FILTER_BYTES_MAX,
        }
    );

    let mut tree = Tree::try_new(default_config(ChooserKind::Customize)).unwrap();
    let mut deep = Vec::with_capacity((DEPTH_MAX + 2) as usize);
    for idx in 0..=(DEPTH_MAX + 1) {
        deep.push(ItemInput {
            id: ItemId::new(u64::from(idx) + 1),
            parent: (idx > 0).then(|| ItemId::new(u64::from(idx))),
            name: b"n".to_vec(),
            text: None,
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(
                CustomizeSection::ServerOptions,
            )),
        });
    }
    assert_eq!(
        tree.rebuild(deep, None),
        Err(TreeError::DepthExceeded {
            id: ItemId::new(u64::from(DEPTH_MAX) + 2),
            max: DEPTH_MAX,
        })
    );

    let mut a = simple_buffer(1, b"a", 1, 1);
    let mut b = simple_buffer(2, b"b", 2, 1);
    a.parent = Some(ItemId::new(2));
    b.parent = Some(ItemId::new(1));
    assert_eq!(
        tree.rebuild(vec![a, b], None),
        Err(TreeError::ParentCycle { id: ItemId::new(1) })
    );

    assert_eq!(
        tree.rebuild(
            vec![simple_buffer(1, b"a", 1, 1), simple_buffer(1, b"b", 2, 1)],
            None
        ),
        Err(TreeError::DuplicateItemId { id: ItemId::new(1) })
    );

    let mut orphan = simple_buffer(1, b"a", 1, 1);
    orphan.parent = Some(ItemId::new(99));
    assert_eq!(
        tree.rebuild(vec![orphan], None),
        Err(TreeError::MissingParent {
            id: ItemId::new(1),
            parent: ItemId::new(99),
        })
    );

    let mut too_many = Vec::with_capacity((ITEMS_MAX + 1) as usize);
    for idx in 0..=ITEMS_MAX {
        too_many.push(simple_buffer(u64::from(idx) + 1, b"x", idx, 1));
    }
    assert_eq!(
        tree.rebuild(too_many, None),
        Err(TreeError::TooManyItems {
            count: ITEMS_MAX + 1,
            max: ITEMS_MAX,
        })
    );

    assert_eq!(
        tree.rebuild(vec![simple_buffer(1, b"a", 1, 1)], None),
        Ok(RebuildOutcome::Ready)
    );
    assert!(matches!(tree.key(key(b"/")), KeyOutcome::Prompt(_)));
    let long_search = vec![b'x'; (SEARCH_BYTES_MAX + 1) as usize];
    assert_eq!(
        tree.answer_prompt(Some(&long_search)),
        Err(TreeError::SearchTooLong {
            bytes: SEARCH_BYTES_MAX + 1,
            max: SEARCH_BYTES_MAX,
        })
    );
}

#[test]
fn replaces_tmux_command_templates_with_quoting() {
    assert_eq!(
        replace_template(b"switch-client -Zt '%%'", b"=a'b:0.").unwrap(),
        b"switch-client -Zt '=a'\\''b:0.'"
    );
    assert_eq!(
        replace_template(b"echo '%%' and '%%'", b"x").unwrap(),
        b"echo 'x' and '%%'"
    );
    assert_eq!(
        replace_template(b"echo \"%%%\"", b"a\"b\\c$d;e~f").unwrap(),
        b"echo \"a\\\"b\\\\c\\$d\\;e\\~f\""
    );
    assert_eq!(
        replace_template(b"cmd %1 and %1%", b"a$b").unwrap(),
        b"cmd a$b and a\\$b"
    );
}

#[test]
fn handles_customize_prompts_errors_and_edits() {
    let mut tree = Tree::try_new(TreeConfig {
        auto_accept_prompts: PromptAccept::AutoAccept,
        customize_target: Some(CustomizeTarget {
            session_name: b"alpha".to_vec(),
            window_index: 0,
            pane_index: 0,
        }),
        ..default_config(ChooserKind::Customize)
    })
    .unwrap();
    let items = vec![
        ItemInput {
            id: ItemId::new(1),
            parent: None,
            name: b"Session Options".to_vec(),
            text: None,
            search_text: Vec::new(),
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(
                CustomizeSection::SessionOptions,
            )),
        },
        ItemInput {
            id: ItemId::new(2),
            parent: Some(ItemId::new(1)),
            name: b"mouse".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]off".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"mouse".to_vec(),
                array_key: None,
                scope: CustomizeScope::GlobalSession,
                kind: CustomizeOptionKind::Flag,
                is_array: false,
                is_hook: false,
                has_pane_scope: false,
                value: b"off".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(3),
            parent: Some(ItemId::new(1)),
            name: b"command-alias[0]".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]a=b".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"command-alias".to_vec(),
                array_key: Some(b"0".to_vec()),
                scope: CustomizeScope::Server,
                kind: CustomizeOptionKind::Editable,
                is_array: true,
                is_hook: false,
                has_pane_scope: false,
                value: b"a=b".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(4),
            parent: None,
            name: b"Global Environment".to_vec(),
            text: None,
            search_text: Vec::new(),
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(
                CustomizeSection::GlobalEnvironment,
            )),
        },
        ItemInput {
            id: ItemId::new(5),
            parent: Some(ItemId::new(4)),
            name: b"FOO".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]bar".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Environment(CustomizeEnvironment {
                name: b"FOO".to_vec(),
                scope: CustomizeScope::GlobalEnvironment,
                value: Some(b"bar".to_vec()),
            })),
        },
        ItemInput {
            id: ItemId::new(6),
            parent: None,
            name: b"Key Table - prefix".to_vec(),
            text: None,
            search_text: Vec::new(),
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(CustomizeSection::KeyTable {
                table: b"prefix".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(7),
            parent: Some(ItemId::new(6)),
            name: b"Repeat".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]off".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::Parent,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::KeyField {
                table: b"prefix".to_vec(),
                key: key(b"x"),
                key_name: b"x".to_vec(),
                field: CustomizeKeyField::Repeat,
            }),
        },
    ];
    assert_eq!(
        tree.rebuild(items, Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(
        tree.view(80, 23).preview_box,
        Some(Rect {
            x: 0,
            y: 11,
            width: 80,
            height: WINDOW_CUSTOMIZE_PREVIEW_HEIGHT
        })
    );

    let KeyOutcome::Prompt(req) = tree.key(key(b"Enter")) else {
        panic!("expected add option prompt");
    };
    assert_eq!(req.kind, PromptKind::CustomizeEdit);
    assert_eq!(req.label, b"New user option: ");
    assert_eq!(req.initial, b"@");
    assert_eq!(
        tree.answer_prompt(Some(b"bad val")).unwrap(),
        KeyOutcome::Message(b"User option name must start with @".to_vec())
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    assert_eq!(
        tree.key(key(b"s")),
        KeyOutcome::Request(CallerRequest::Customize(
            CustomizeRequest::ToggleOptionFlag {
                name: b"mouse".to_vec(),
                scope: CustomizeScope::Session,
            }
        ))
    );
    assert_eq!(
        tree.key(key(b"S")),
        KeyOutcome::Request(CallerRequest::Customize(
            CustomizeRequest::ToggleOptionFlag {
                name: b"mouse".to_vec(),
                scope: CustomizeScope::GlobalSession,
            }
        ))
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    let KeyOutcome::Prompt(rename_req) = tree.key(key(b"a")) else {
        panic!("expected array key rename prompt");
    };
    assert_eq!(rename_req.label, b"(command-alias[0]) ");
    assert_eq!(rename_req.initial, b"0");
    assert_eq!(
        tree.answer_prompt(Some(b"1")).unwrap(),
        KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::RenameArrayKey {
            name: b"command-alias".to_vec(),
            old_key: b"0".to_vec(),
            new_key: b"1".to_vec(),
            scope: CustomizeScope::Server,
        }))
    );

    let KeyOutcome::Confirm(unset_req) = tree.key(key(b"u")) else {
        panic!("expected unset confirm");
    };
    assert_eq!(unset_req.label, b"Unset command-alias[0]? ");
    assert_eq!(unset_req.auto_accept, PromptAccept::AutoAccept);
    assert_eq!(
        tree.answer_prompt(Some(b"y")).unwrap(),
        KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::UnsetItems(
            vec![ItemId::new(3),]
        )))
    );
    assert_eq!(tree.current(), Some(ItemId::new(2)));

    assert_eq!(tree.key(key(b"G")), KeyOutcome::Changed);
    assert_eq!(
        tree.key(key(b"Enter")),
        KeyOutcome::Request(CallerRequest::Customize(
            CustomizeRequest::ToggleKeyRepeat {
                table: b"prefix".to_vec(),
                key: key(b"x"),
            }
        ))
    );
}

#[test]
fn handles_buffer_client_tree_actions_and_wide_utf8_trimming() {
    assert_eq!(
        ChooserKind::Tree(TreeScope::Panes).default_command(),
        Some(WINDOW_TREE_DEFAULT_COMMAND)
    );
    assert_eq!(
        ChooserKind::Buffer.default_command(),
        Some(WINDOW_BUFFER_DEFAULT_COMMAND)
    );
    assert_eq!(
        ChooserKind::Client.default_command(),
        Some(WINDOW_CLIENT_DEFAULT_COMMAND)
    );

    let mut btree = Tree::try_new(default_config(ChooserKind::Buffer)).unwrap();
    let mut b1 = simple_buffer(1, b"buf0", 2, 10);
    b1.text = Some("hello\u{4e2d}\u{6587}world".as_bytes().to_vec());
    let b2 = simple_buffer(2, b"buf1", 1, 5);
    assert_eq!(btree.rebuild(vec![b1, b2], None), Ok(RebuildOutcome::Ready));
    let view = btree.view(18, 10);
    assert_eq!(view.rows[0].expand_marker, ExpandMarker::None);
    assert_eq!(view.rows[0].rendered, "(0) buf0: hello\u{4e2d}".as_bytes());

    assert_eq!(btree.key(key(b"Down")), KeyOutcome::Changed);
    assert_eq!(
        btree.key(key(b"d")),
        KeyOutcome::Request(CallerRequest::DeleteBuffers(vec![ItemId::new(2)]))
    );
    assert_eq!(btree.current(), Some(ItemId::new(1)));
    assert_eq!(
        btree.key(key(b"P")),
        KeyOutcome::RunCommands {
            commands: Vec::new(),
            after: AfterCommands::Close,
        }
    );

    let mut ctree = Tree::try_new(default_config(ChooserKind::Client)).unwrap();
    let c1 = ItemInput {
        id: ItemId::new(10),
        parent: None,
        name: b"/dev/pts/0".to_vec(),
        text: Some(b"session alpha".to_vec()),
        search_text: Vec::new(),
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Client {
            width: 80,
            height: 24,
            creation: 1,
            activity: 1,
            name: b"/dev/pts/0".to_vec(),
        },
        payload: ItemPayload::Client {
            tty_name: b"/dev/pts/0".to_vec(),
        },
    };
    assert_eq!(ctree.rebuild(vec![c1], None), Ok(RebuildOutcome::Ready));
    assert_eq!(
        ctree.key(key(b"x")),
        KeyOutcome::Request(CallerRequest::DetachClients {
            ids: vec![ItemId::new(10)],
            mode: ClientDetachMode::DetachKill,
        })
    );

    let mut wtree = Tree::try_new(default_config(ChooserKind::Tree(TreeScope::Windows))).unwrap();
    let s0 = ItemInput {
        id: ItemId::new(1),
        parent: None,
        name: b"s0".to_vec(),
        text: Some(b"2 windows".to_vec()),
        search_text: Vec::new(),
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Session {
            id: 0,
            creation: 0,
            activity: 0,
            name: b"s0".to_vec(),
        },
        payload: ItemPayload::Tree(TreeItem::Session {
            session_id: 0,
            name: b"s0".to_vec(),
            window_count: 2,
            active_window: 0,
        }),
    };
    let w0 = ItemInput {
        id: ItemId::new(2),
        parent: Some(ItemId::new(1)),
        name: b"0".to_vec(),
        text: Some(b"w0".to_vec()),
        search_text: Vec::new(),
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Window {
            index: 0,
            creation: 0,
            activity: 0,
            width: 80,
            height: 24,
            name: b"w0".to_vec(),
        },
        payload: ItemPayload::Tree(TreeItem::Window {
            session_id: 0,
            session_name: b"s0".to_vec(),
            window_index: 0,
            pane_count: 1,
            active_pane: 0,
        }),
    };
    let w1 = ItemInput {
        id: ItemId::new(3),
        parent: Some(ItemId::new(1)),
        name: b"1".to_vec(),
        text: Some(b"w1".to_vec()),
        search_text: Vec::new(),
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Window {
            index: 1,
            creation: 1,
            activity: 1,
            width: 80,
            height: 24,
            name: b"w1".to_vec(),
        },
        payload: ItemPayload::Tree(TreeItem::Window {
            session_id: 0,
            session_name: b"s0".to_vec(),
            window_index: 1,
            pane_count: 1,
            active_pane: 0,
        }),
    };
    assert_eq!(
        wtree.rebuild(
            vec![s0, w0, w1],
            Some(InitialMark::TreeStart {
                session: ItemId::new(1),
                window: ItemId::new(2),
                pane: ItemId::new(2),
                window_pane_count: 1,
            })
        ),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(
        wtree.key(key(b"J")),
        KeyOutcome::Request(CallerRequest::SwapWindows {
            current: ItemId::new(2),
            other: ItemId::new(3),
        })
    );
    assert_eq!(wtree.key(key(b"F1")), KeyOutcome::Changed);
    assert!(wtree.help_visible());
    assert_eq!(
        wtree.key(KeyCode::from_raw(FOCUS_IN)),
        KeyOutcome::Unchanged
    );
    assert!(wtree.help_visible());
    assert_eq!(wtree.key(key(b"a")), KeyOutcome::Changed);
    assert!(!wtree.help_visible());
    assert_eq!(
        wtree.key(KeyCode::from_raw(u64::MAX)),
        KeyOutcome::Unchanged
    );
}

fn simple_session(
    id: u64,
    session_id: u32,
    name: &[u8],
    text: &[u8],
    window_count: u32,
    active_window: u32,
) -> ItemInput {
    ItemInput {
        id: ItemId::new(id),
        parent: None,
        name: name.to_vec(),
        text: Some(text.to_vec()),
        search_text: vec![name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Session {
            id: session_id,
            creation: u64::from(session_id),
            activity: u64::from(session_id),
            name: name.to_vec(),
        },
        payload: ItemPayload::Tree(TreeItem::Session {
            session_id,
            name: name.to_vec(),
            window_count,
            active_window,
        }),
    }
}

fn simple_client(id: u64, name: &[u8], width: u32) -> ItemInput {
    ItemInput {
        id: ItemId::new(id),
        parent: None,
        name: name.to_vec(),
        text: Some(b"session alpha".to_vec()),
        search_text: vec![name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::Client {
            width,
            height: 24,
            creation: id,
            activity: id,
            name: name.to_vec(),
        },
        payload: ItemPayload::Client {
            tty_name: name.to_vec(),
        },
    }
}

#[test]
fn clamps_preview_offset_when_children_fit_or_hit_bounds() {
    let mut tree = Tree::try_new(default_config(ChooserKind::Tree(TreeScope::Sessions))).unwrap();
    let s0 = simple_session(1, 0, b"alpha", b"2 windows (attached)", 2, 0);
    let s1 = simple_session(2, 1, b"beta", b"4 windows", 4, 0);
    let s2 = simple_session(3, 2, b"gamma", b"4 windows", 4, 3);
    assert_eq!(
        tree.rebuild(vec![s0, s1, s2], Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );

    assert_eq!(tree.preview_offset(), 0);
    assert_eq!(tree.key(key(b">")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 0);
    assert_eq!(tree.key(key(b"<")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 0);
    assert_eq!(
        tree.view(80, 23).preview_scroll,
        Some(PreviewScroll {
            start: 0,
            end: 2,
            total: 2,
            offset: 0,
            has_left: false,
            has_right: false,
        })
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    assert_eq!(tree.key(key(b">")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 1);
    assert_eq!(tree.key(key(b">")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 1);
    assert_eq!(
        tree.view(80, 23).preview_scroll,
        Some(PreviewScroll {
            start: 1,
            end: 4,
            total: 4,
            offset: 1,
            has_left: true,
            has_right: false,
        })
    );
    assert_eq!(tree.key(key(b"<")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 0);
    assert_eq!(
        tree.view(80, 23).preview_scroll,
        Some(PreviewScroll {
            start: 0,
            end: 3,
            total: 4,
            offset: 0,
            has_left: false,
            has_right: true,
        })
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    assert_eq!(tree.key(key(b">")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), 0);
    assert_eq!(tree.key(key(b"<")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), -1);
    assert_eq!(tree.key(key(b"<")), KeyOutcome::Changed);
    assert_eq!(tree.preview_offset(), -1);
}

#[test]
fn moves_selection_per_tagged_item_on_buffer_delete_and_client_detach() {
    let mut btree = Tree::try_new(TreeConfig {
        sort_order: Some(SortOrder::Name),
        ..default_config(ChooserKind::Buffer)
    })
    .unwrap();
    let bufs = vec![
        simple_buffer(1, b"A", 1, 1),
        simple_buffer(2, b"B", 2, 1),
        simple_buffer(3, b"C", 3, 1),
        simple_buffer(4, b"D", 4, 1),
    ];
    assert_eq!(
        btree.rebuild(bufs, Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(btree.key(key(b"t")), KeyOutcome::Changed);
    assert_eq!(btree.key(key(b"t")), KeyOutcome::Changed);
    assert_eq!(btree.key(key(b"Home")), KeyOutcome::Changed);
    assert_eq!(
        btree.key(key(b"D")),
        KeyOutcome::Request(CallerRequest::DeleteBuffers(vec![
            ItemId::new(1),
            ItemId::new(2),
        ]))
    );
    assert_eq!(btree.current(), Some(ItemId::new(3)));
    assert_eq!(
        btree.rebuild(
            vec![simple_buffer(3, b"C", 3, 1), simple_buffer(4, b"D", 4, 1)],
            None
        ),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(btree.current(), Some(ItemId::new(3)));

    let mut ctree = Tree::try_new(TreeConfig {
        sort_order: Some(SortOrder::Size),
        ..default_config(ChooserKind::Client)
    })
    .unwrap();
    let clients = vec![
        simple_client(10, b"/dev/pts/0", 80),
        simple_client(11, b"/dev/pts/1", 90),
        simple_client(12, b"/dev/pts/2", 100),
        simple_client(13, b"/dev/pts/3", 110),
        simple_client(14, b"/dev/pts/4", 120),
    ];
    assert_eq!(
        ctree.rebuild(clients, Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(ctree.key(key(b"Down")), KeyOutcome::Changed);
    assert_eq!(ctree.key(key(b"t")), KeyOutcome::Changed);
    assert_eq!(ctree.key(key(b"t")), KeyOutcome::Changed);
    assert_eq!(ctree.key(key(b"Up")), KeyOutcome::Changed);
    assert_eq!(ctree.key(key(b"Up")), KeyOutcome::Changed);
    assert_eq!(
        ctree.key(key(b"D")),
        KeyOutcome::Request(CallerRequest::DetachClients {
            ids: vec![ItemId::new(11), ItemId::new(12)],
            mode: ClientDetachMode::Detach,
        })
    );
    assert_eq!(ctree.current(), Some(ItemId::new(13)));
    assert_eq!(
        ctree.rebuild(
            vec![
                simple_client(10, b"/dev/pts/0", 80),
                simple_client(13, b"/dev/pts/3", 110),
                simple_client(14, b"/dev/pts/4", 120),
            ],
            None
        ),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(ctree.current(), Some(ItemId::new(13)));
}

#[test]
fn customize_inherited_prompt_names_target_and_unset_resets_global_builtin() {
    let mut tree = Tree::try_new(TreeConfig {
        customize_target: Some(CustomizeTarget {
            session_name: b"alpha".to_vec(),
            window_index: 2,
            pane_index: 1,
        }),
        ..default_config(ChooserKind::Customize)
    })
    .unwrap();
    let items = vec![
        ItemInput {
            id: ItemId::new(1),
            parent: None,
            name: b"Session Options".to_vec(),
            text: None,
            search_text: Vec::new(),
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Expanded),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(
                CustomizeSection::SessionOptions,
            )),
        },
        ItemInput {
            id: ItemId::new(2),
            parent: Some(ItemId::new(1)),
            name: b"status-left".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]custom-global".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"status-left".to_vec(),
                array_key: None,
                scope: CustomizeScope::GlobalSession,
                kind: CustomizeOptionKind::Editable,
                is_array: false,
                is_hook: false,
                has_pane_scope: false,
                value: b"custom-global".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(3),
            parent: Some(ItemId::new(1)),
            name: b"pane-border-format".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]fmt".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"pane-border-format".to_vec(),
                array_key: None,
                scope: CustomizeScope::GlobalWindow,
                kind: CustomizeOptionKind::Editable,
                is_array: false,
                is_hook: false,
                has_pane_scope: true,
                value: b"fmt".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(4),
            parent: Some(ItemId::new(1)),
            name: b"status-right".to_vec(),
            text: Some(b"#[reverse](session alpha)#[default] local".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"status-right".to_vec(),
                array_key: None,
                scope: CustomizeScope::Session,
                kind: CustomizeOptionKind::Editable,
                is_array: false,
                is_hook: false,
                has_pane_scope: false,
                value: b"local".to_vec(),
            })),
        },
        ItemInput {
            id: ItemId::new(5),
            parent: Some(ItemId::new(1)),
            name: b"@custom".to_vec(),
            text: Some(b"#[fg=themelightgrey]#[ignore]val".to_vec()),
            search_text: Vec::new(),
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Option(CustomizeOption {
                name: b"@custom".to_vec(),
                array_key: None,
                scope: CustomizeScope::GlobalSession,
                kind: CustomizeOptionKind::Editable,
                is_array: false,
                is_hook: false,
                has_pane_scope: false,
                value: b"val".to_vec(),
            })),
        },
    ];
    assert_eq!(
        tree.rebuild(items, Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    let KeyOutcome::Prompt(req) = tree.key(key(b"s")) else {
        panic!("expected status-left session prompt");
    };
    assert_eq!(req.label, b"(status-left, for session alpha) ");
    assert_eq!(req.initial, b"custom-global");
    assert_eq!(tree.answer_prompt(None).unwrap(), KeyOutcome::Unchanged);

    let KeyOutcome::Prompt(global_req) = tree.key(key(b"S")) else {
        panic!("expected status-left global prompt");
    };
    assert_eq!(global_req.label, b"(status-left, global) ");
    assert_eq!(tree.answer_prompt(None).unwrap(), KeyOutcome::Unchanged);

    let KeyOutcome::Confirm(unset_req) = tree.key(key(b"u")) else {
        panic!("expected status-left unset confirm");
    };
    assert_eq!(unset_req.label, b"Unset status-left? ");
    assert_eq!(
        tree.answer_prompt(Some(b"y")).unwrap(),
        KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::ResetItems(
            vec![ItemId::new(2)]
        )))
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    let KeyOutcome::Prompt(pane_req) = tree.key(key(b"s")) else {
        panic!("expected pane-border-format pane prompt");
    };
    assert_eq!(pane_req.label, b"(pane-border-format, for pane 1) ");
    assert_eq!(tree.answer_prompt(None).unwrap(), KeyOutcome::Unchanged);
    let KeyOutcome::Prompt(win_req) = tree.key(key(b"w")) else {
        panic!("expected pane-border-format window prompt");
    };
    assert_eq!(win_req.label, b"(pane-border-format, for window 2) ");
    assert_eq!(tree.answer_prompt(None).unwrap(), KeyOutcome::Unchanged);

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    assert!(matches!(tree.key(key(b"u")), KeyOutcome::Confirm(_)));
    assert_eq!(
        tree.answer_prompt(Some(b"y")).unwrap(),
        KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::UnsetItems(
            vec![ItemId::new(4)]
        )))
    );

    assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
    assert!(matches!(tree.key(key(b"u")), KeyOutcome::Confirm(_)));
    assert_eq!(
        tree.answer_prompt(Some(b"y")).unwrap(),
        KeyOutcome::Request(CallerRequest::Customize(CustomizeRequest::UnsetItems(
            vec![ItemId::new(5)]
        )))
    );
}

#[test]
fn records_customize_short_screen_fix_with_exact_rows() {
    let mut tree = Tree::try_new(TreeConfig {
        width: 80,
        height: 12,
        ..default_config(ChooserKind::Customize)
    })
    .unwrap();
    let sections = [
        (
            1,
            b"Server Options".as_slice(),
            CustomizeSection::ServerOptions,
        ),
        (
            2,
            b"Session Options".as_slice(),
            CustomizeSection::SessionOptions,
        ),
        (
            3,
            b"Window & Pane Options".as_slice(),
            CustomizeSection::WindowPaneOptions,
        ),
    ];
    let items: Vec<ItemInput> = sections
        .into_iter()
        .map(|(id, name, sec)| ItemInput {
            id: ItemId::new(id),
            parent: None,
            name: name.to_vec(),
            text: None,
            search_text: vec![name.to_vec()],
            tag_policy: TagPolicy::Disabled,
            initial_expanded: Some(ExpandState::Collapsed),
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(CustomizeItem::Section(sec)),
        })
        .collect();
    assert_eq!(
        tree.rebuild(items, Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(tree.layout_fix(), Some(TreeFix::CustomizeShortScreenBlank));
    assert_eq!(
        TreeFix::CustomizeShortScreenBlank.quirk_id(),
        "modes.tree-customize-short-screen-blank"
    );
    let view = tree.view(80, 12);
    assert_eq!(view.fix, Some(TreeFix::CustomizeShortScreenBlank));
    assert_eq!(view.tree_height, 12);
    assert_eq!(view.preview_box, None);
    let rendered: Vec<&[u8]> = view.rows.iter().map(|r| r.rendered.as_slice()).collect();
    assert_eq!(
        rendered,
        vec![
            b"(0) Server Options".as_slice(),
            b"(1) Session Options".as_slice(),
            b"(2) Window & Pane Options".as_slice(),
        ]
    );
    assert_eq!(tree.view(80, 13).fix, None);
    assert_eq!(tree.view(80, 13).tree_height, 1);
}

#[test]
fn records_big_preview_one_row_wrap_fix_with_exact_rows() {
    let mut tree = Tree::try_new(TreeConfig {
        preview: PreviewMode::Big,
        width: 80,
        height: 1,
        ..default_config(ChooserKind::Tree(TreeScope::Sessions))
    })
    .unwrap();
    let s0 = simple_session(1, 0, b"alpha", b"1 windows (attached)", 1, 0);
    let s1 = simple_session(2, 1, b"beta", b"1 windows", 1, 0);
    assert_eq!(
        tree.rebuild(vec![s0, s1], Some(InitialMark::First)),
        Ok(RebuildOutcome::Ready)
    );
    assert_eq!(tree.layout_fix(), Some(TreeFix::BigPreviewOneRowWraps));
    assert_eq!(
        TreeFix::BigPreviewOneRowWraps.quirk_id(),
        "modes.tree-big-preview-one-row-wraps"
    );
    let view = tree.view(80, 1);
    assert_eq!(view.fix, Some(TreeFix::BigPreviewOneRowWraps));
    assert_eq!(view.tree_height, 1);
    assert_eq!(view.preview_box, None);
    let rendered: Vec<&[u8]> = view.rows.iter().map(|r| r.rendered.as_slice()).collect();
    assert_eq!(
        rendered,
        vec![b"(0) alpha: 1 windows (attached)".as_slice()]
    );
    assert_eq!(tree.view(80, 2).fix, None);
    assert_eq!(tree.view(80, 2).tree_height, 2);
}
