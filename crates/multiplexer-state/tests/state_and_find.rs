use multiplexer_layout::{Rect, SplitAxis};
use multiplexer_state::{
    ActivityStamp, BorderStatus, CapacityKind, ClientId, ClientSpec, DetachMode,
    KillOtherLinksOutcome, LINKS_MAX, Limits, LinkRef, LinkSpec, LinkWindowOutcome, MarkedPane,
    MarkedSpec, NewSessionSpec, NewWindowSpec, PaneFlags, PaneId, PaneRect, PaneSpec,
    SessionGroupSpec, SessionId, SessionSpec, SnapshotError, SnapshotSpec, SplitPaneSpec, State,
    StateError, WINDOW_SIZE_MAX, WINDOWS_MAX, WindowId, WindowLinkSnapshot, WindowSpec,
    find::{
        CanFail, Direction, FindContext, FindError, FindFix, FindFixes, FindFlags, FindLimitError,
        FindOutcome, FindState, FindType, GLOB_STEPS_MAX, MouseTarget, TargetKind, find_client,
        resolve, resolve_from_mouse, resolve_neighbor, resolve_position, resolve_target,
        resolve_with_mouse,
    },
};

fn test_limits() -> Limits {
    Limits {
        sessions: 16,
        windows: 32,
        links: 64,
        panes: 64,
        panes_per_window: 16,
        queue_depth: 16,
    }
}

fn tiled_pane(id: u32, x: i32, y: i32, width: u32, height: u32, tty: &[u8]) -> PaneSpec {
    let rect = PaneRect {
        x,
        y,
        width,
        height,
    };
    PaneSpec {
        id: PaneId::new(id),
        pid: 1000_u32.saturating_add(id),
        raw: rect,
        full: rect,
        active_point: id,
        tty: tty.to_vec(),
        flags: PaneFlags::DEFAULT_TILED,
    }
}

fn single_session_with_client() -> State {
    let state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: b"s0".to_vec(),
                attached: 1,
                activity: ActivityStamp::new(10, 0),
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(0),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name: b"w0".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(0, 0, 0, 80, 24, b"/dev/pts/0")],
                active_pane: PaneId::new(0),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(0)],
                modal_pane: None,
            }],
            clients: vec![ClientSpec {
                name: b"/dev/pts/9".to_vec(),
                tty: b"/dev/pts/9".to_vec(),
                session: Some(SessionId::new(0)),
                activity: ActivityStamp::new(20, 0),
                tmux_pane: None,
            }],
            marked: None,
        },
    )
    .unwrap();
    state.check_invariants().unwrap();
    state
}

#[test]
fn fix_active_session_unset_fills_attached_session() {
    let state = single_session_with_client();
    let attached_ctx = FindContext::from_client(Some(ClientId::new(0)));
    let expected_state = FindState {
        session: Some(SessionId::new(0)),
        link: Some(LinkRef {
            session: SessionId::new(0),
            index: 0,
        }),
        window: Some(WindowId::new(0)),
        pane: Some(PaneId::new(0)),
        index: -1,
    };

    for target in [b"@".as_slice(), b"{active}", b"{current}"] {
        let res = resolve(
            &state,
            &attached_ctx,
            Some(target),
            FindType::Pane,
            FindFlags::CANFAIL,
        )
        .unwrap();
        assert_eq!(res.outcome, FindOutcome::Found(expected_state));
        assert_eq!(res.fixes.as_slice(), &[FindFix::ActiveSessionUnset]);
    }

    let detached = resolve(
        &state,
        &FindContext::empty(),
        Some(b"@"),
        FindType::Pane,
        FindFlags::CANFAIL,
    )
    .unwrap();
    assert_eq!(
        detached.outcome,
        FindOutcome::Failed {
            message: b"no current client".to_vec(),
            reported: true,
            state: FindState::empty(),
        }
    );
    assert!(detached.fixes.is_empty());
}

#[test]
fn fix_active_server_exit_resolves_session_target() {
    let state = single_session_with_client();
    let attached_ctx = FindContext::from_client(Some(ClientId::new(0)));
    let expected_state = FindState {
        session: Some(SessionId::new(0)),
        link: Some(LinkRef {
            session: SessionId::new(0),
            index: 0,
        }),
        window: Some(WindowId::new(0)),
        pane: Some(PaneId::new(0)),
        index: -1,
    };

    for target in [b"@".as_slice(), b"{active}", b"{current}"] {
        let res = resolve(
            &state,
            &attached_ctx,
            Some(target),
            FindType::Session,
            FindFlags::NONE,
        )
        .unwrap();
        assert_eq!(res.outcome, FindOutcome::Found(expected_state));
        assert_eq!(res.fixes.as_slice(), &[FindFix::ActiveSessionUnset]);
    }
}

#[test]
fn fix_canfail_partial_state_discards_foreign_pane() {
    let state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![
                SessionSpec {
                    id: SessionId::new(0),
                    name: b"s0".to_vec(),
                    attached: 0,
                    activity: ActivityStamp::new(2, 0),
                    default_width: 80,
                    default_height: 24,
                    links: vec![
                        LinkSpec {
                            index: 0,
                            window: WindowId::new(0),
                        },
                        LinkSpec {
                            index: 1,
                            window: WindowId::new(1),
                        },
                    ],
                    current_index: 0,
                    last_indices: vec![1],
                },
                SessionSpec {
                    id: SessionId::new(1),
                    name: b"s1".to_vec(),
                    attached: 0,
                    activity: ActivityStamp::new(1, 0),
                    default_width: 80,
                    default_height: 24,
                    links: vec![LinkSpec {
                        index: 0,
                        window: WindowId::new(2),
                    }],
                    current_index: 0,
                    last_indices: Vec::new(),
                },
            ],
            session_groups: Vec::new(),
            windows: vec![
                WindowSpec {
                    id: WindowId::new(0),
                    name: b"w0".to_vec(),
                    width: 80,
                    height: 24,
                    pane_base_index: 0,
                    border_status: BorderStatus::Off,
                    panes: vec![tiled_pane(0, 0, 0, 80, 24, b"/dev/pts/0")],
                    active_pane: PaneId::new(0),
                    last_panes: Vec::new(),
                    z_order: vec![PaneId::new(0)],
                    modal_pane: None,
                },
                WindowSpec {
                    id: WindowId::new(1),
                    name: b"w1".to_vec(),
                    width: 80,
                    height: 24,
                    pane_base_index: 0,
                    border_status: BorderStatus::Off,
                    panes: vec![tiled_pane(1, 0, 0, 80, 24, b"/dev/pts/1")],
                    active_pane: PaneId::new(1),
                    last_panes: Vec::new(),
                    z_order: vec![PaneId::new(1)],
                    modal_pane: None,
                },
                WindowSpec {
                    id: WindowId::new(2),
                    name: b"w2".to_vec(),
                    width: 80,
                    height: 24,
                    pane_base_index: 0,
                    border_status: BorderStatus::Off,
                    panes: vec![tiled_pane(2, 0, 0, 80, 24, b"/dev/pts/2")],
                    active_pane: PaneId::new(2),
                    last_panes: Vec::new(),
                    z_order: vec![PaneId::new(2)],
                    modal_pane: None,
                },
            ],
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    state.check_invariants().unwrap();

    let in_window = resolve(
        &state,
        &FindContext::empty(),
        Some(b"s0:1.%0"),
        FindType::Pane,
        FindFlags::CANFAIL,
    )
    .unwrap();
    assert_eq!(
        in_window.outcome,
        FindOutcome::Failed {
            message: b"can't find pane: %0".to_vec(),
            reported: false,
            state: FindState {
                session: Some(SessionId::new(0)),
                link: Some(LinkRef {
                    session: SessionId::new(0),
                    index: 1,
                }),
                window: Some(WindowId::new(1)),
                pane: None,
                index: 1,
            },
        }
    );
    assert_eq!(in_window.fixes.as_slice(), &[FindFix::CanFailPartialState]);

    let in_session = resolve(
        &state,
        &FindContext::empty(),
        Some(b"s0:.%2"),
        FindType::Pane,
        FindFlags::CANFAIL,
    )
    .unwrap();
    assert_eq!(
        in_session.outcome,
        FindOutcome::Failed {
            message: b"can't find pane: %2".to_vec(),
            reported: false,
            state: FindState {
                session: Some(SessionId::new(0)),
                link: None,
                window: None,
                pane: None,
                index: -1,
            },
        }
    );
    assert_eq!(in_session.fixes.as_slice(), &[FindFix::CanFailPartialState]);
}

#[test]
fn glob_work_limit_fails_with_error_to_caller() {
    let mut name = vec![b'['; 114];
    name.push(b'x');
    let mut pattern = Vec::with_capacity(115);
    pattern.push(b'*');
    pattern.extend(std::iter::repeat_n(b'[', 114));

    let state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: name.clone(),
                attached: 0,
                activity: ActivityStamp::new(1, 0),
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(0),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name,
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(0, 0, 0, 80, 24, b"")],
                active_pane: PaneId::new(0),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(0)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();

    assert_eq!(
        resolve(
            &state,
            &FindContext::empty(),
            Some(&pattern),
            FindType::Session,
            FindFlags::CANFAIL,
        ),
        Err(FindLimitError::GlobStepLimit { max: 1_000_000 })
    );

    let mut win_target = b"$0:".to_vec();
    win_target.extend_from_slice(&pattern);
    assert_eq!(
        resolve(
            &state,
            &FindContext::empty(),
            Some(&win_target),
            FindType::Window,
            FindFlags::NONE,
        ),
        Err(FindLimitError::GlobStepLimit { max: 1_000_000 })
    );

    assert_eq!(
        resolve_target(&state, Some(&pattern), TargetKind::Session, CanFail::Yes),
        Err(FindError::Tmux(
            b"glob match exceeded 1000000 steps".to_vec()
        ))
    );
}

fn build_glob_budget_state(
    session_count: u32,
    first_session_windows: u32,
    bracket_len: usize,
) -> State {
    let mut windows = Vec::new();
    let mut sessions = Vec::new();
    let mut next_id = 0u32;
    let make_name = |tag: u8| {
        let mut name = vec![b'['; bracket_len];
        name.push(b'a' + tag);
        name
    };
    for s in 0..session_count {
        let win_count = if s == 0 { first_session_windows } else { 1 };
        let mut links = Vec::new();
        for link_index in 0..win_count {
            let wid = next_id;
            next_id += 1;
            let tag = u8::try_from(wid).unwrap();
            windows.push(WindowSpec {
                id: WindowId::new(wid),
                name: make_name(tag),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(wid, 0, 0, 80, 24, b"")],
                active_pane: PaneId::new(wid),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(wid)],
                modal_pane: None,
            });
            links.push(LinkSpec {
                index: link_index,
                window: WindowId::new(wid),
            });
        }
        sessions.push(SessionSpec {
            id: SessionId::new(s),
            name: make_name(u8::try_from(s).unwrap()),
            attached: 0,
            activity: ActivityStamp::new(i64::from(session_count - s), 0),
            default_width: 80,
            default_height: 24,
            links,
            current_index: 0,
            last_indices: Vec::new(),
        });
    }
    State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions,
            session_groups: Vec::new(),
            windows,
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap()
}

#[test]
fn glob_work_budget_is_shared_across_all_candidates_in_one_lookup() {
    let bracket_len = 80;
    let mut pattern = Vec::with_capacity(bracket_len + 1);
    pattern.push(b'*');
    pattern.extend(std::iter::repeat_n(b'[', bracket_len));

    let mut win_target = b"$0:".to_vec();
    win_target.extend_from_slice(&pattern);

    let two_each = build_glob_budget_state(2, 2, bracket_len);
    let mut expected_session_msg = b"can't find session: ".to_vec();
    expected_session_msg.extend_from_slice(&pattern);
    let session_miss = resolve(
        &two_each,
        &FindContext::empty(),
        Some(&pattern),
        FindType::Session,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        session_miss.outcome,
        FindOutcome::Failed {
            message: expected_session_msg,
            reported: true,
            state: FindState::empty(),
        }
    );

    let mut expected_window_msg = b"can't find window: ".to_vec();
    expected_window_msg.extend_from_slice(&pattern);
    let window_miss = resolve(
        &two_each,
        &FindContext::empty(),
        Some(&win_target),
        FindType::Window,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        window_miss.outcome,
        FindOutcome::Failed {
            message: expected_window_msg,
            reported: true,
            state: FindState {
                session: Some(SessionId::new(0)),
                link: None,
                window: Some(WindowId::new(0)),
                pane: None,
                index: -1,
            },
        }
    );

    assert_eq!(
        resolve(
            &two_each,
            &FindContext::empty(),
            Some(&pattern),
            FindType::Window,
            FindFlags::NONE,
        ),
        Err(FindLimitError::GlobStepLimit {
            max: GLOB_STEPS_MAX,
        })
    );

    let four_sessions = build_glob_budget_state(4, 1, bracket_len);
    assert_eq!(
        resolve(
            &four_sessions,
            &FindContext::empty(),
            Some(&pattern),
            FindType::Session,
            FindFlags::NONE,
        ),
        Err(FindLimitError::GlobStepLimit {
            max: GLOB_STEPS_MAX,
        })
    );

    let four_windows = build_glob_budget_state(1, 4, bracket_len);
    assert_eq!(
        resolve(
            &four_windows,
            &FindContext::empty(),
            Some(&win_target),
            FindType::Window,
            FindFlags::NONE,
        ),
        Err(FindLimitError::GlobStepLimit {
            max: GLOB_STEPS_MAX,
        })
    );
}

#[test]
fn mouse_target_answers_not_covered_after_current_check() {
    let empty = State::try_new(test_limits()).unwrap();
    let empty_res = resolve(
        &empty,
        &FindContext::empty(),
        Some(b"{mouse}"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        empty_res.outcome,
        FindOutcome::Failed {
            message: b"no current target".to_vec(),
            reported: true,
            state: FindState::empty(),
        }
    );

    let state = single_session_with_client();
    for target in [b"=".as_slice(), b"{mouse}"] {
        let res = resolve(
            &state,
            &FindContext::empty(),
            Some(target),
            FindType::Pane,
            FindFlags::NONE,
        )
        .unwrap();
        assert_eq!(
            res.outcome,
            FindOutcome::Failed {
                message: b"no mouse target".to_vec(),
                reported: true,
                state: FindState::empty(),
            }
        );
        assert!(res.fixes.is_empty());
    }

    let mut live = State::try_new(test_limits()).unwrap();
    let sid = live.allocate_session_id().unwrap();
    let wid = live.allocate_window_id().unwrap();
    let p0 = live.allocate_pane_id().unwrap();
    live.commit_new_session(NewSessionSpec {
        id: sid,
        name: b"s0".to_vec(),
        window_id: wid,
        window_name: b"w0".to_vec(),
        pane_id: p0,
        pid: 1,
        width: 80,
        height: 24,
        now_ms: 10,
    })
    .unwrap();
    let p1 = live.allocate_pane_id().unwrap();
    live.commit_split_pane(SplitPaneSpec {
        window: wid,
        target_pane: p0,
        axis: SplitAxis::LeftRight,
        new_pane: p1,
        pid: 2,
        detach: DetachMode::Detached,
    })
    .unwrap();
    let mouse = MouseTarget {
        session: Some(sid),
        window: Some(wid),
        pane: Some(p1),
    };
    let expected_pane = FindState {
        session: Some(sid),
        link: Some(LinkRef {
            session: sid,
            index: 0,
        }),
        window: Some(wid),
        pane: Some(p1),
        index: -1,
    };
    for target in [b"=".as_slice(), b"{mouse}"] {
        let res = resolve_with_mouse(
            &live,
            &FindContext::empty(),
            Some(mouse),
            Some(target),
            FindType::Pane,
            FindFlags::NONE,
        )
        .unwrap();
        assert_eq!(res.outcome, FindOutcome::Found(expected_pane));
    }
    assert_eq!(resolve_from_mouse(&live, mouse), Some(expected_pane));
    let win_res = resolve_with_mouse(
        &live,
        &FindContext::empty(),
        Some(mouse),
        Some(b"="),
        FindType::Window,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        win_res.outcome,
        FindOutcome::Found(FindState {
            pane: Some(p0),
            ..expected_pane
        })
    );
}

#[test]
fn snapshot_loader_counters_groups_clients_and_validation() {
    let mut state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![
                SessionSpec {
                    id: SessionId::new(5),
                    name: b"zeta".to_vec(),
                    attached: 1,
                    activity: ActivityStamp::new(100, 0),
                    default_width: 80,
                    default_height: 24,
                    links: vec![
                        LinkSpec {
                            index: 7,
                            window: WindowId::new(9),
                        },
                        LinkSpec {
                            index: 2,
                            window: WindowId::new(4),
                        },
                    ],
                    current_index: 7,
                    last_indices: vec![2],
                },
                SessionSpec {
                    id: SessionId::new(2),
                    name: b"alpha".to_vec(),
                    attached: 0,
                    activity: ActivityStamp::new(50, 0),
                    default_width: 80,
                    default_height: 24,
                    links: vec![
                        LinkSpec {
                            index: 2,
                            window: WindowId::new(4),
                        },
                        LinkSpec {
                            index: 7,
                            window: WindowId::new(9),
                        },
                    ],
                    current_index: 2,
                    last_indices: vec![7],
                },
            ],
            session_groups: vec![SessionGroupSpec {
                name: b"grp".to_vec(),
                sessions: vec![SessionId::new(5), SessionId::new(2)],
            }],
            windows: vec![
                WindowSpec {
                    id: WindowId::new(4),
                    name: b"shared".to_vec(),
                    width: 80,
                    height: 24,
                    pane_base_index: 1,
                    border_status: BorderStatus::Top,
                    panes: vec![
                        tiled_pane(3, 0, 1, 80, 11, b"/dev/pts/3"),
                        tiled_pane(12, 0, 13, 80, 11, b"/dev/pts/12"),
                    ],
                    active_pane: PaneId::new(3),
                    last_panes: vec![PaneId::new(12)],
                    z_order: vec![PaneId::new(3), PaneId::new(12)],
                    modal_pane: None,
                },
                WindowSpec {
                    id: WindowId::new(9),
                    name: b"solo".to_vec(),
                    width: 80,
                    height: 24,
                    pane_base_index: 0,
                    border_status: BorderStatus::Off,
                    panes: vec![tiled_pane(8, 0, 0, 80, 24, b"/dev/pts/8")],
                    active_pane: PaneId::new(8),
                    last_panes: Vec::new(),
                    z_order: vec![PaneId::new(8)],
                    modal_pane: None,
                },
            ],
            clients: vec![
                ClientSpec {
                    name: b"cli0".to_vec(),
                    tty: b"/dev/pts/20".to_vec(),
                    session: Some(SessionId::new(5)),
                    activity: ActivityStamp::new(30, 0),
                    tmux_pane: None,
                },
                ClientSpec {
                    name: b"cli1".to_vec(),
                    tty: b"/dev/pts/99".to_vec(),
                    session: None,
                    activity: ActivityStamp::new(40, 0),
                    tmux_pane: Some(b"%8".to_vec()),
                },
            ],
            marked: Some(MarkedSpec {
                session: SessionId::new(2),
                link_index: 2,
                pane: PaneId::new(12),
            }),
        },
    )
    .unwrap();
    state.check_invariants().unwrap();

    assert_eq!(
        state.session_group_of(SessionId::new(5)),
        Some(b"grp".as_slice())
    );
    assert_eq!(
        state.session_group_of(SessionId::new(2)),
        Some(b"grp".as_slice())
    );
    assert_eq!(
        state.marked_pane(),
        Some(MarkedPane {
            session: SessionId::new(2),
            link_index: 2,
            window: WindowId::new(4),
            pane: PaneId::new(12),
        })
    );

    assert_eq!(
        resolve_position(&state, WindowId::new(4), b"left"),
        Some(PaneId::new(12))
    );
    assert_eq!(
        resolve_neighbor(&state, WindowId::new(4), PaneId::new(3), Direction::Down),
        Some(PaneId::new(12))
    );

    let prefer_unattached = resolve(
        &state,
        &FindContext::empty(),
        None,
        FindType::Session,
        FindFlags::PREFER_UNATTACHED,
    )
    .unwrap();
    assert_eq!(
        prefer_unattached.outcome,
        FindOutcome::Found(FindState {
            session: Some(SessionId::new(2)),
            link: Some(LinkRef {
                session: SessionId::new(2),
                index: 2,
            }),
            window: Some(WindowId::new(4)),
            pane: Some(PaneId::new(3)),
            index: 2,
        })
    );

    let via_tmux_pane = resolve(
        &state,
        &FindContext::from_client(Some(ClientId::new(1))),
        Some(b""),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        via_tmux_pane.outcome,
        FindOutcome::Found(FindState {
            session: Some(SessionId::new(5)),
            link: Some(LinkRef {
                session: SessionId::new(5),
                index: 7,
            }),
            window: Some(WindowId::new(9)),
            pane: Some(PaneId::new(8)),
            index: 7,
        })
    );

    assert_eq!(
        find_client(&state, &FindContext::empty(), Some(b"pts/20:")),
        Some(ClientId::new(0))
    );
    assert_eq!(
        find_client(
            &state,
            &FindContext::from_client(Some(ClientId::new(1))),
            None
        ),
        Some(ClientId::new(0))
    );

    assert_eq!(state.allocate_session_id().unwrap(), SessionId::new(6));
    assert_eq!(state.allocate_window_id().unwrap(), WindowId::new(10));
    assert_eq!(state.allocate_pane_id().unwrap(), PaneId::new(13));
    assert_eq!(state.allocate_client_id().unwrap(), ClientId::new(2));

    let mut closed = Vec::new();
    state.kill_window(WindowId::new(4), &mut closed).unwrap();
    assert_eq!(closed, vec![PaneId::new(3), PaneId::new(12)]);
    assert_eq!(state.marked_pane(), None);
    assert_eq!(state.session_count(), 2);
    assert_eq!(
        state.session_group_of(SessionId::new(5)),
        Some(b"grp".as_slice())
    );
    assert_eq!(
        state.session_group_of(SessionId::new(2)),
        Some(b"grp".as_slice())
    );
    state.check_invariants().unwrap();

    state.kill_window(WindowId::new(9), &mut closed).unwrap();
    assert_eq!(state.session_count(), 0);
    assert_eq!(state.client(ClientId::new(0)).unwrap().session, None);
    state.check_invariants().unwrap();
}

#[test]
fn snapshot_loader_rejects_invalid_specs_and_exhausted_max_id() {
    let bad_mark = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: b"s0".to_vec(),
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(0),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name: b"w0".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(0, 0, 0, 80, 24, b"")],
                active_pane: PaneId::new(0),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(0)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: Some(MarkedSpec {
                session: SessionId::new(0),
                link_index: 0,
                pane: PaneId::new(99),
            }),
        },
    );
    assert_eq!(
        bad_mark.unwrap_err(),
        SnapshotError::MarkedPaneNotInWindow {
            window: WindowId::new(0),
            pane: PaneId::new(99),
        }
    );

    let mut max_id_state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(u32::MAX),
                name: b"max".to_vec(),
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(u32::MAX),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(u32::MAX),
                name: b"w".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(u32::MAX, 0, 0, 80, 24, b"")],
                active_pane: PaneId::new(u32::MAX),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(u32::MAX)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    max_id_state.check_invariants().unwrap();
    assert_eq!(
        max_id_state.allocate_session_id(),
        Err(StateError::IdExhausted { kind: "session" })
    );
    assert_eq!(
        max_id_state.allocate_window_id(),
        Err(StateError::IdExhausted { kind: "window" })
    );
    assert_eq!(
        max_id_state.allocate_pane_id(),
        Err(StateError::IdExhausted { kind: "pane" })
    );
}

fn new_session(state: &mut State, name: &[u8], now_ms: u64) -> (SessionId, WindowId, PaneId) {
    let s = state.allocate_session_id().unwrap();
    let w = state.allocate_window_id().unwrap();
    let p = state.allocate_pane_id().unwrap();
    state
        .commit_new_session(NewSessionSpec {
            id: s,
            name: name.to_vec(),
            window_id: w,
            window_name: b"w".to_vec(),
            pane_id: p,
            pid: 1000,
            width: 80,
            height: 24,
            now_ms,
        })
        .unwrap();
    (s, w, p)
}

fn new_window(
    state: &mut State,
    session: SessionId,
    index: u32,
    detach: DetachMode,
) -> (WindowId, PaneId) {
    let w = state.allocate_window_id().unwrap();
    let p = state.allocate_pane_id().unwrap();
    state
        .commit_new_window(NewWindowSpec {
            session,
            index,
            window_id: w,
            window_name: b"w".to_vec(),
            pane_id: p,
            pid: 1001,
            width: 80,
            height: 24,
            detach,
        })
        .unwrap();
    (w, p)
}

#[test]
fn session_groups_synchronize_links_and_check_capacity() {
    let limits = Limits {
        sessions: 4,
        windows: 8,
        links: 6,
        panes: 8,
        panes_per_window: 4,
        queue_depth: 4,
    };
    let mut state = State::try_new(limits).unwrap();
    let (s0, w0, _) = new_session(&mut state, b"s0", 1);
    let (w1, _) = new_window(&mut state, s0, 1, DetachMode::Select);
    let (s1, w2, _) = new_session(&mut state, b"s1", 2);
    let (s2, w3, _) = new_session(&mut state, b"s2", 3);
    state.add_session_to_group(b"grp", s0).unwrap();
    state.add_session_to_group(b"grp", s1).unwrap();
    assert_eq!(state.window(w2), None);
    let mut links = Vec::new();
    state.collect_session_links(s1, &mut links);
    assert_eq!(
        links,
        vec![
            WindowLinkSnapshot {
                session: s1,
                index: 0,
                window: w0,
            },
            WindowLinkSnapshot {
                session: s1,
                index: 1,
                window: w1,
            },
        ]
    );
    assert_eq!(state.session(s0).unwrap().current_window_index, 1);
    assert_eq!(state.session(s1).unwrap().current_window_index, 0);
    assert_eq!(
        state.link_window(s0, 0, s1, 4, DetachMode::Detached),
        Err(StateError::SessionsAreGrouped)
    );
    let w4 = state.allocate_window_id().unwrap();
    let p4 = state.allocate_pane_id().unwrap();
    assert_eq!(
        state.commit_new_window(NewWindowSpec {
            session: s0,
            index: 2,
            window_id: w4,
            window_name: b"over".to_vec(),
            pane_id: p4,
            pid: 1002,
            width: 80,
            height: 24,
            detach: DetachMode::Detached,
        }),
        Err(StateError::CapacityExceeded {
            kind: CapacityKind::Links,
            max: 6,
        })
    );
    assert_eq!(state.window(w4), None);
    assert_eq!(
        state.link_window(s2, 0, s0, 5, DetachMode::Detached),
        Err(StateError::CapacityExceeded {
            kind: CapacityKind::Links,
            max: 6,
        })
    );
    let mut closed = Vec::new();
    state.kill_window(w3, &mut closed).unwrap();
    state
        .commit_new_window(NewWindowSpec {
            session: s0,
            index: 2,
            window_id: w4,
            window_name: b"shared".to_vec(),
            pane_id: p4,
            pid: 1002,
            width: 80,
            height: 24,
            detach: DetachMode::Detached,
        })
        .unwrap();
    state.collect_session_links(s1, &mut links);
    assert_eq!(
        links,
        vec![
            WindowLinkSnapshot {
                session: s1,
                index: 0,
                window: w0,
            },
            WindowLinkSnapshot {
                session: s1,
                index: 1,
                window: w1,
            },
            WindowLinkSnapshot {
                session: s1,
                index: 2,
                window: w4,
            },
        ]
    );
    assert_eq!(state.session(s1).unwrap().current_window_index, 0);
    state.check_invariants().unwrap();
}

#[test]
fn session_group_sync_handles_link_window_kill_other_and_snapshot_mismatch() {
    let mut state = State::try_new(test_limits()).unwrap();
    let (s0, w0, _) = new_session(&mut state, b"s0", 1);
    let (s1, _, _) = new_session(&mut state, b"s1", 2);
    let (s2, w2, _) = new_session(&mut state, b"s2", 3);
    state.add_session_to_group(b"grp", s0).unwrap();
    state.add_session_to_group(b"grp", s1).unwrap();
    state
        .link_window(s2, 0, s0, 3, DetachMode::Detached)
        .unwrap();
    state
        .link_window(s0, 0, s0, 5, DetachMode::Detached)
        .unwrap();
    let mut links = Vec::new();
    state.collect_session_links(s1, &mut links);
    assert_eq!(
        links,
        vec![
            WindowLinkSnapshot {
                session: s1,
                index: 0,
                window: w0,
            },
            WindowLinkSnapshot {
                session: s1,
                index: 3,
                window: w2,
            },
            WindowLinkSnapshot {
                session: s1,
                index: 5,
                window: w0,
            },
        ]
    );
    let mut closed = Vec::new();
    let outcome = state
        .kill_other_links_in_session(s0, 0, &mut closed)
        .unwrap();
    assert_eq!(outcome, KillOtherLinksOutcome::KeptDoubleLinkedTarget);
    state.collect_session_links(s1, &mut links);
    assert_eq!(
        links,
        vec![WindowLinkSnapshot {
            session: s1,
            index: 0,
            window: w0,
        }]
    );
    state.check_invariants().unwrap();

    let mismatch = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![
                SessionSpec {
                    id: SessionId::new(0),
                    name: b"a".to_vec(),
                    attached: 0,
                    activity: ActivityStamp::ZERO,
                    default_width: 80,
                    default_height: 24,
                    links: vec![LinkSpec {
                        index: 0,
                        window: WindowId::new(0),
                    }],
                    current_index: 0,
                    last_indices: Vec::new(),
                },
                SessionSpec {
                    id: SessionId::new(1),
                    name: b"b".to_vec(),
                    attached: 0,
                    activity: ActivityStamp::ZERO,
                    default_width: 80,
                    default_height: 24,
                    links: vec![LinkSpec {
                        index: 1,
                        window: WindowId::new(0),
                    }],
                    current_index: 1,
                    last_indices: Vec::new(),
                },
            ],
            session_groups: vec![SessionGroupSpec {
                name: b"g".to_vec(),
                sessions: vec![SessionId::new(0), SessionId::new(1)],
            }],
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name: b"w0".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![tiled_pane(0, 0, 0, 80, 24, b"")],
                active_pane: PaneId::new(0),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(0)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: None,
        },
    );
    assert_eq!(
        mismatch.unwrap_err(),
        SnapshotError::SessionGroupLinksMismatch {
            name: b"g".to_vec(),
        }
    );
}

#[test]
fn activity_stamps_stay_ordered_past_a_thousand_in_one_millisecond() {
    let mut state = State::try_new(test_limits()).unwrap();
    let (s0, _, _) = new_session(&mut state, b"s0", 1);
    state.touch_session_activity(s0, 5_250).unwrap();
    assert_eq!(
        state.session_activity(s0).unwrap(),
        ActivityStamp::new(5, 250_000)
    );
    for _ in 0..1_500 {
        state.touch_session_activity(s0, 5_250).unwrap();
    }
    let crowded = state.session_activity(s0).unwrap();
    assert_eq!(crowded, ActivityStamp::new(5, 251_500));
    state.touch_session_activity(s0, 5_251).unwrap();
    let next = state.session_activity(s0).unwrap();
    assert_eq!(next, ActivityStamp::new(5, 251_501));
    assert!(next.is_newer_than(crowded));
    state.touch_session_activity(s0, 6_000).unwrap();
    assert_eq!(
        state.session_activity(s0).unwrap(),
        ActivityStamp::new(6, 0)
    );
    for _ in 0..1_001 {
        state.touch_session_activity(s0, 6_999).unwrap();
    }
    assert_eq!(
        state.session_activity(s0).unwrap(),
        ActivityStamp::new(7, 0)
    );
}

#[test]
fn splits_advance_pane_active_point_and_load_initializes_counter() {
    let mut state = State::try_new(test_limits()).unwrap();
    let (s0, w0, p0) = new_session(&mut state, b"s0", 1);
    let p1 = state.allocate_pane_id().unwrap();
    state
        .commit_split_pane(SplitPaneSpec {
            window: w0,
            target_pane: p0,
            axis: SplitAxis::LeftRight,
            new_pane: p1,
            pid: 1001,
            detach: DetachMode::Select,
        })
        .unwrap();
    let p2 = state.allocate_pane_id().unwrap();
    state
        .commit_split_pane(SplitPaneSpec {
            window: w0,
            target_pane: p1,
            axis: SplitAxis::TopBottom,
            new_pane: p2,
            pid: 1002,
            detach: DetachMode::Select,
        })
        .unwrap();
    let p3 = state.allocate_pane_id().unwrap();
    state
        .commit_split_pane(SplitPaneSpec {
            window: w0,
            target_pane: p0,
            axis: SplitAxis::LeftRight,
            new_pane: p3,
            pid: 1003,
            detach: DetachMode::Select,
        })
        .unwrap();
    state.check_invariants().unwrap();

    assert_eq!(state.pane_detail(p0).unwrap().active_point, 1);
    assert_eq!(state.pane_detail(p1).unwrap().active_point, 2);
    assert_eq!(state.pane_detail(p2).unwrap().active_point, 3);
    assert_eq!(state.pane_detail(p3).unwrap().active_point, 4);

    let res = resolve(
        &state,
        &FindContext::empty(),
        Some(b".{right-of}"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        res.outcome,
        FindOutcome::Found(FindState {
            session: Some(s0),
            link: Some(LinkRef {
                session: s0,
                index: 0,
            }),
            window: Some(w0),
            pane: Some(p2),
            index: 0,
        })
    );

    let mut loaded = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: b"s0".to_vec(),
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(0),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name: b"w0".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                panes: vec![PaneSpec {
                    active_point: 42,
                    ..tiled_pane(0, 0, 0, 80, 24, b"")
                }],
                active_pane: PaneId::new(0),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(0)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    let (_, loaded_new_pane) = new_window(&mut loaded, SessionId::new(0), 1, DetachMode::Detached);
    assert_eq!(
        loaded.pane_detail(loaded_new_pane).unwrap().active_point,
        43
    );
}

#[test]
fn snapshot_checks_dimensions_and_list_lengths_before_allocation() {
    let valid_spec = || SnapshotSpec {
        sessions: vec![SessionSpec {
            id: SessionId::new(0),
            name: b"s0".to_vec(),
            attached: 0,
            activity: ActivityStamp::ZERO,
            default_width: 80,
            default_height: 24,
            links: vec![LinkSpec {
                index: 0,
                window: WindowId::new(0),
            }],
            current_index: 0,
            last_indices: Vec::new(),
        }],
        session_groups: Vec::new(),
        windows: vec![WindowSpec {
            id: WindowId::new(0),
            name: b"w0".to_vec(),
            width: 80,
            height: 24,
            pane_base_index: 0,
            border_status: BorderStatus::Off,
            panes: vec![tiled_pane(0, 0, 0, 80, 24, b"")],
            active_pane: PaneId::new(0),
            last_panes: Vec::new(),
            z_order: vec![PaneId::new(0)],
            modal_pane: None,
        }],
        clients: Vec::new(),
        marked: None,
    };

    let mut wide_window = valid_spec();
    wide_window.windows[0].width = WINDOW_SIZE_MAX + 1;
    assert_eq!(
        State::from_snapshot(test_limits(), wide_window).unwrap_err(),
        SnapshotError::WindowSizeInvalid {
            window: WindowId::new(0),
            width: WINDOW_SIZE_MAX + 1,
            height: 24,
        }
    );

    let mut bad_pane = valid_spec();
    bad_pane.windows[0].panes[0].raw.width = WINDOW_SIZE_MAX + 1;
    assert_eq!(
        State::from_snapshot(test_limits(), bad_pane).unwrap_err(),
        SnapshotError::PaneSizeInvalid {
            window: WindowId::new(0),
            pane: PaneId::new(0),
            width: WINDOW_SIZE_MAX + 1,
            height: 24,
        }
    );

    let mut long_group = valid_spec();
    long_group.session_groups.push(SessionGroupSpec {
        name: b"g".to_vec(),
        sessions: vec![SessionId::new(0); 2],
    });
    assert_eq!(
        State::from_snapshot(test_limits(), long_group).unwrap_err(),
        SnapshotError::ListTooLong {
            kind: "session group members",
            len: 2,
            max: 1,
        }
    );

    let mut long_last_panes = valid_spec();
    long_last_panes.windows[0].last_panes = vec![PaneId::new(0)];
    assert_eq!(
        State::from_snapshot(test_limits(), long_last_panes).unwrap_err(),
        SnapshotError::ListTooLong {
            kind: "window last panes",
            len: 1,
            max: 0,
        }
    );

    let mut long_last_indices = valid_spec();
    long_last_indices.sessions[0].last_indices = vec![0];
    assert_eq!(
        State::from_snapshot(test_limits(), long_last_indices).unwrap_err(),
        SnapshotError::ListTooLong {
            kind: "session last windows",
            len: 1,
            max: 0,
        }
    );
}

#[test]
fn non_canfail_foreign_pane_matches_tmux_without_reporting_fix() {
    let mut state = State::try_new(test_limits()).unwrap();
    let (s0, w0, p0) = new_session(&mut state, b"s0", 1);
    let (w1, _) = new_window(&mut state, s0, 1, DetachMode::Detached);
    let (_, w2, p2) = new_session(&mut state, b"s1", 2);
    let _ = w0;

    let in_window = resolve(
        &state,
        &FindContext::empty(),
        Some(b"s0:1.%0"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        in_window.outcome,
        FindOutcome::Failed {
            message: b"can't find pane: %0".to_vec(),
            reported: true,
            state: FindState {
                session: Some(s0),
                link: Some(LinkRef {
                    session: s0,
                    index: 1,
                }),
                window: Some(w1),
                pane: Some(p0),
                index: 1,
            },
        }
    );
    assert!(in_window.fixes.is_empty());

    let in_session = resolve(
        &state,
        &FindContext::empty(),
        Some(b"s0:.%2"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        in_session.outcome,
        FindOutcome::Failed {
            message: b"can't find pane: %2".to_vec(),
            reported: true,
            state: FindState {
                session: Some(s0),
                link: None,
                window: Some(w2),
                pane: Some(p2),
                index: -1,
            },
        }
    );
    assert!(in_session.fixes.is_empty());
}

#[test]
fn link_window_moves_mark_within_session_and_keeps_mark_across_sessions() {
    let mut state = State::try_new(test_limits()).unwrap();
    let (s0, w0, p0) = new_session(&mut state, b"s0", 1);
    let (s1, _, _) = new_session(&mut state, b"s1", 2);
    state.set_marked_pane(s0, 0, p0).unwrap();

    let same_session = state
        .link_window_with_outcome(s0, 0, s0, 3, DetachMode::Detached)
        .unwrap();
    assert_eq!(same_session, LinkWindowOutcome::SameAsTmux);
    assert_eq!(same_session.quirk_id(), None);
    assert_eq!(
        state.marked_pane(),
        Some(MarkedPane {
            session: s0,
            link_index: 3,
            window: w0,
            pane: p0,
        })
    );
    let resolved_same = resolve(
        &state,
        &FindContext::empty(),
        Some(b"~"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        resolved_same.outcome,
        FindOutcome::Found(FindState {
            session: Some(s0),
            link: Some(LinkRef {
                session: s0,
                index: 3,
            }),
            window: Some(w0),
            pane: Some(p0),
            index: -1,
        })
    );

    let across_sessions = state
        .link_window_with_outcome(s0, 3, s1, 5, DetachMode::Detached)
        .unwrap();
    assert_eq!(across_sessions, LinkWindowOutcome::KeptMarkAcrossSessions);
    assert_eq!(
        across_sessions.quirk_id(),
        Some("find.link-window-breaks-mark")
    );
    assert_eq!(
        state.marked_pane(),
        Some(MarkedPane {
            session: s0,
            link_index: 3,
            window: w0,
            pane: p0,
        })
    );
    let resolved_across = resolve(
        &state,
        &FindContext::empty(),
        Some(b"~"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(resolved_across.outcome, resolved_same.outcome);
    state.check_invariants().unwrap();
}

#[test]
fn pane_index_honors_pane_base_index() {
    let state = State::from_snapshot(
        test_limits(),
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: b"s0".to_vec(),
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links: vec![LinkSpec {
                    index: 0,
                    window: WindowId::new(0),
                }],
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows: vec![WindowSpec {
                id: WindowId::new(0),
                name: b"w0".to_vec(),
                width: 80,
                height: 24,
                pane_base_index: 1,
                border_status: BorderStatus::Off,
                panes: vec![
                    tiled_pane(10, 0, 0, 39, 24, b"/dev/pts/10"),
                    tiled_pane(11, 40, 0, 40, 24, b"/dev/pts/11"),
                ],
                active_pane: PaneId::new(10),
                last_panes: Vec::new(),
                z_order: vec![PaneId::new(10), PaneId::new(11)],
                modal_pane: None,
            }],
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    assert_eq!(state.pane(PaneId::new(10)).unwrap().index, 1);
    assert_eq!(state.pane(PaneId::new(11)).unwrap().index, 2);
    assert_eq!(state.pane_detail(PaneId::new(10)).unwrap().index, 1);
    assert_eq!(state.pane_detail(PaneId::new(11)).unwrap().index, 2);
    let lookup_first = resolve(
        &state,
        &FindContext::empty(),
        Some(b".1"),
        FindType::Pane,
        FindFlags::NONE,
    )
    .unwrap();
    assert_eq!(
        lookup_first.outcome,
        FindOutcome::Found(FindState {
            session: Some(SessionId::new(0)),
            link: Some(LinkRef {
                session: SessionId::new(0),
                index: 0,
            }),
            window: Some(WindowId::new(0)),
            pane: Some(PaneId::new(10)),
            index: 0,
        })
    );
}

#[test]
fn snapshot_loads_max_sorted_links_and_kills_other_windows_linearly() {
    let link_count = LINKS_MAX;
    let window_count = WINDOWS_MAX;
    let limits = Limits {
        sessions: 1,
        windows: window_count,
        links: link_count,
        panes: window_count,
        panes_per_window: 1,
        queue_depth: 1,
    };
    let mut links = Vec::with_capacity(link_count as usize);
    for idx in 0..link_count {
        links.push(LinkSpec {
            index: idx,
            window: WindowId::new(idx % window_count),
        });
    }
    let mut windows = Vec::with_capacity(window_count as usize);
    for idx in 0..window_count {
        windows.push(WindowSpec {
            id: WindowId::new(idx),
            name: b"w".to_vec(),
            width: 80,
            height: 24,
            pane_base_index: 0,
            border_status: BorderStatus::Off,
            panes: vec![tiled_pane(idx, 0, 0, 80, 24, b"")],
            active_pane: PaneId::new(idx),
            last_panes: Vec::new(),
            z_order: vec![PaneId::new(idx)],
            modal_pane: None,
        });
    }
    let mut state = State::from_snapshot(
        limits,
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: b"big".to_vec(),
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links,
                current_index: 0,
                last_indices: Vec::new(),
            }],
            session_groups: Vec::new(),
            windows,
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    state.check_invariants().unwrap();
    assert_eq!(
        state.session(SessionId::new(0)).unwrap().window_count,
        link_count
    );
    assert_eq!(
        state
            .window_link(SessionId::new(0), link_count - 1)
            .unwrap()
            .window,
        WindowId::new((link_count - 1) % window_count)
    );

    let mut closed = Vec::new();
    let keep = window_count / 2;
    let outcome = state
        .kill_other_links_in_session(SessionId::new(0), keep, &mut closed)
        .unwrap();
    assert_eq!(outcome, KillOtherLinksOutcome::KeptDoubleLinkedTarget);
    assert_eq!(closed.len(), (window_count - 1) as usize);
    assert_eq!(state.session(SessionId::new(0)).unwrap().window_count, 1);
    assert_eq!(
        state.window_link(SessionId::new(0), keep).unwrap().window,
        WindowId::new(keep)
    );
    state.check_invariants().unwrap();
}

#[test]
fn find_fixes_push_and_pane_rect_conversion_never_panic() {
    let mut fixes = FindFixes::empty();
    fixes.push(FindFix::ActiveSessionUnset);
    fixes.push(FindFix::ActiveServerExit);
    fixes.push(FindFix::CanFailPartialState);
    fixes.push(FindFix::ActiveSessionUnset);
    assert_eq!(
        fixes.as_slice(),
        &[
            FindFix::ActiveSessionUnset,
            FindFix::ActiveServerExit,
            FindFix::CanFailPartialState,
        ]
    );

    let past_max = u32::try_from(i32::MAX).unwrap() + 1;
    assert_eq!(
        PaneRect::from_layout_rect(Rect {
            x: past_max,
            y: 0,
            width: 10,
            height: 10,
        }),
        None
    );
    assert_eq!(
        PaneRect::from_layout_rect(Rect {
            x: 0,
            y: past_max,
            width: 10,
            height: 10,
        }),
        None
    );
    assert_eq!(
        PaneRect::from_layout_rect(Rect {
            x: u32::try_from(i32::MAX).unwrap(),
            y: u32::try_from(i32::MAX).unwrap(),
            width: 10,
            height: 10,
        }),
        Some(PaneRect {
            x: i32::MAX,
            y: i32::MAX,
            width: 10,
            height: 10,
        })
    );
}

#[test]
fn kill_server_max_scale_double_linked_event_buffer() {
    const WINDOWS: u32 = 8_192;
    const NAME_LEN: usize = 1_024;
    let limits = Limits {
        sessions: 1,
        windows: WINDOWS,
        links: WINDOWS * 2,
        panes: WINDOWS,
        panes_per_window: 1,
        queue_depth: 16,
    };
    let mut links = Vec::with_capacity((WINDOWS * 2) as usize);
    let mut windows = Vec::with_capacity(WINDOWS as usize);
    let mut last_indices = Vec::with_capacity((WINDOWS * 2 - 1) as usize);
    for idx in 0..WINDOWS {
        links.push(LinkSpec {
            index: idx * 2,
            window: WindowId::new(idx),
        });
        links.push(LinkSpec {
            index: idx * 2 + 1,
            window: WindowId::new(idx),
        });
        windows.push(WindowSpec {
            id: WindowId::new(idx),
            name: vec![b'w'; NAME_LEN],
            width: 80,
            height: 24,
            pane_base_index: 0,
            border_status: BorderStatus::Off,
            panes: vec![tiled_pane(idx, 0, 0, 80, 24, b"")],
            active_pane: PaneId::new(idx),
            last_panes: Vec::new(),
            z_order: vec![PaneId::new(idx)],
            modal_pane: None,
        });
    }
    for idx in (1..WINDOWS * 2).rev() {
        last_indices.push(idx);
    }
    let mut state = State::from_snapshot(
        limits,
        SnapshotSpec {
            sessions: vec![SessionSpec {
                id: SessionId::new(0),
                name: vec![b's'; NAME_LEN],
                attached: 0,
                activity: ActivityStamp::ZERO,
                default_width: 80,
                default_height: 24,
                links,
                current_index: 0,
                last_indices,
            }],
            session_groups: Vec::new(),
            windows,
            clients: Vec::new(),
            marked: None,
        },
    )
    .unwrap();
    let mut closed = Vec::new();
    state.kill_session(SessionId::new(0), &mut closed).unwrap();
    assert_eq!(closed.len(), WINDOWS as usize);
    let mut unlinked = 0_u32;
    let mut win_closed = 0_u32;
    let mut sess_closed = 0_u32;
    for event in state.events() {
        match event {
            multiplexer_state::StateEvent::WindowUnlinked { .. } => unlinked += 1,
            multiplexer_state::StateEvent::WindowClosed { .. } => win_closed += 1,
            multiplexer_state::StateEvent::SessionClosed { .. } => sess_closed += 1,
            _ => {}
        }
    }
    assert_eq!(unlinked, WINDOWS * 2);
    assert_eq!(win_closed, WINDOWS);
    assert_eq!(sess_closed, 1);
}
