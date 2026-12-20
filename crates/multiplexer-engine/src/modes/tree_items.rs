use multiplexer_modes::tree::{
    Align, ChooserKind, DrawAsParent, InitialMark, ItemId, ItemInput, ItemPayload, RebuildOutcome,
    SortKeys, TagPolicy, TreeError, TreeItem,
};
use multiplexer_state::{PaneId, SessionId, WindowId};
use multiplexer_text::key::{KeyCode, KeyParse};

use crate::{
    commands::merge_needed_queries,
    expand::ExpandError,
    io::{PaneFactQuery, ResolvedFactValue},
    mode_views::{collect_session_preview_slots, collect_window_preview_slots},
    stores::Stores,
    variables::FormatTarget,
};

use super::customize_items::build_customize_tree_items;
use super::templates::{expand_with_stores_facts_locals_tagged, format_is_true};
use super::tree::client_visible_in_chooser;
use super::{KeyStepResult, PaneMode, PaneModeKind, TreeMeta, TreeModeState};

pub(crate) enum RebuildError {
    Expand(ExpandError),
    Tree(TreeError),
}

pub(super) fn apply_rebuild_error(err: RebuildError, pane: PaneId, step: &mut KeyStepResult) {
    match err {
        RebuildError::Expand(ExpandError::NotBuilt(reason)) => step.not_built = Some(reason),
        RebuildError::Expand(ExpandError::StepLimit { max }) => {
            step.error = Some(format!("format expansion exceeded {max} steps").into_bytes());
        }
        RebuildError::Expand(ExpandError::OutputLimit { max }) => {
            step.error = Some(format!("format output exceeded {max} bytes").into_bytes());
        }
        RebuildError::Expand(ExpandError::CompileLimit(reason)) => {
            step.error = Some(reason.to_string().into_bytes());
        }
        RebuildError::Expand(ExpandError::BufferOverflow) => {
            step.error = Some(b"format output overflow".to_vec());
        }
        RebuildError::Expand(ExpandError::NeedFacts(queries)) => {
            step.needed_rebuild_facts = Some((pane, queries));
        }
        RebuildError::Tree(tree_err) => step.error = Some(tree_err.to_string().into_bytes()),
    }
}

pub(crate) fn rebuild_pane_tree_if_active(
    stores: &mut Stores,
    pane: PaneId,
) -> Option<Vec<PaneFactQuery>> {
    let is_tree = matches!(
        stores.modes.pane_top_mode(pane),
        Some(
            PaneModeKind::Tree
                | PaneModeKind::Buffer
                | PaneModeKind::Client
                | PaneModeKind::Customize
        )
    );
    if !is_tree {
        return None;
    }
    match rebuild_pane_tree(stores, pane) {
        Err(RebuildError::Expand(ExpandError::NeedFacts(queries))) => Some(queries),
        Ok(()) | Err(_) => None,
    }
}

pub(super) struct TreeExpandContext<'a> {
    pub(super) stores: &'a Stores,
    resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    missing_queries: Vec<PaneFactQuery>,
}

impl<'a> TreeExpandContext<'a> {
    const fn new(
        stores: &'a Stores,
        resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    ) -> Self {
        Self {
            stores,
            resolved_facts,
            missing_queries: Vec::new(),
        }
    }

    pub(super) fn expand(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
    ) -> Result<Option<Vec<u8>>, RebuildError> {
        self.expand_with_locals(template, target, &[])
    }

    fn expand_pane_tagged(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
    ) -> Result<Option<Vec<u8>>, RebuildError> {
        let tag = target
            .pane
            .map_or(crate::format_jobs::FORMAT_TAG_NONE, |pid| {
                crate::format_jobs::FORMAT_TAG_PANE | pid.raw()
            });
        self.expand_with_locals_tagged(template, target, &[], tag)
    }

    pub(super) fn expand_with_locals(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
        locals: &[(&[u8], &[u8])],
    ) -> Result<Option<Vec<u8>>, RebuildError> {
        self.expand_with_locals_tagged(
            template,
            target,
            locals,
            crate::format_jobs::FORMAT_TAG_NONE,
        )
    }

    fn expand_with_locals_tagged(
        &mut self,
        template: &[u8],
        target: FormatTarget<'_>,
        locals: &[(&[u8], &[u8])],
        job_tag: u32,
    ) -> Result<Option<Vec<u8>>, RebuildError> {
        match expand_with_stores_facts_locals_tagged(
            self.stores,
            template,
            target,
            locals,
            self.resolved_facts,
            job_tag,
        ) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(ExpandError::NeedFacts(queries)) => {
                merge_needed_queries(&mut self.missing_queries, queries);
                Ok(None)
            }
            Err(err) => Err(RebuildError::Expand(err)),
        }
    }
}

pub(super) struct BuiltTreeItems {
    pub(super) items: Vec<ItemInput>,
    pub(super) meta: Vec<(ItemId, TreeMeta)>,
    pub(super) mark: Option<InitialMark>,
    pub(super) fixes: Vec<&'static str>,
}

pub(super) fn push_unique_fix(fixes: &mut Vec<&'static str>, fix: &'static str) {
    if !fixes.contains(&fix) {
        fixes.push(fix);
    }
}

pub(crate) fn build_and_install_tree(
    stores: &Stores,
    state: &mut TreeModeState,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<(), RebuildError> {
    let filter = state.tree.filter().map(<[u8]>::to_vec);
    let built = build_tree_items(stores, state, filter.as_deref(), &[], resolved_facts)?;
    let mut fixes = built.fixes;
    let outcome = state
        .tree
        .rebuild(built.items, built.mark)
        .map_err(RebuildError::Tree)?;
    let used_unfiltered = outcome == RebuildOutcome::FilterNoMatches;
    if used_unfiltered {
        let all = build_tree_items(stores, state, None, &[], resolved_facts)?;
        for fix in all.fixes {
            push_unique_fix(&mut fixes, fix);
        }
        state
            .tree
            .rebuild_unfiltered(all.items, all.mark)
            .map_err(RebuildError::Tree)?;
        state.meta = all.meta;
    } else {
        state.meta = built.meta;
    }
    if state.key_format.as_deref().is_some_and(|kf| !kf.is_empty()) {
        let height = state.tree.line_count().clamp(1, 10_000);
        let view = state.tree.view(80, height);
        let line_map: Vec<(ItemId, u32)> = view
            .rows
            .iter()
            .map(|row| (row.id, row.line_index))
            .collect();
        if !line_map.is_empty() {
            let eff_filter = if used_unfiltered {
                None
            } else {
                filter.as_deref()
            };
            let rebuilt = build_tree_items(stores, state, eff_filter, &line_map, resolved_facts)?;
            for fix in rebuilt.fixes {
                push_unique_fix(&mut fixes, fix);
            }
            if used_unfiltered {
                state
                    .tree
                    .rebuild_unfiltered(rebuilt.items, rebuilt.mark)
                    .map_err(RebuildError::Tree)?;
            } else {
                let _ = state
                    .tree
                    .rebuild(rebuilt.items, rebuilt.mark)
                    .map_err(RebuildError::Tree)?;
            }
            state.meta = rebuilt.meta;
        }
    }
    state.customize_fixes = fixes;
    Ok(())
}

pub(super) fn rebuild_pane_tree(stores: &mut Stores, pane: PaneId) -> Result<(), RebuildError> {
    rebuild_pane_tree_with_facts(stores, pane, &[])
}

pub(crate) fn rebuild_pane_tree_with_facts(
    stores: &mut Stores,
    pane: PaneId,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<(), RebuildError> {
    let Some(mut state) = stores
        .modes
        .pane_mut(pane)
        .and_then(|p| p.stack.last_mut())
        .and_then(|entry| match &mut entry.mode {
            PaneMode::Tree(state) => Some(state.clone()),
            _ => None,
        })
    else {
        return Ok(());
    };
    build_and_install_tree(stores, &mut state, resolved_facts)?;
    state.rebuild_gen = state.rebuild_gen.wrapping_add(1);
    if let Some(PaneMode::Tree(slot)) = stores
        .modes
        .pane_mut(pane)
        .and_then(|p| p.stack.last_mut())
        .map(|entry| &mut entry.mode)
    {
        *slot = state;
    }
    stores.note_tree_just_built(pane);
    Ok(())
}

pub(crate) enum UpdatePaneMode {
    Unchanged,
    Updated,
    NeedFacts(Vec<PaneFactQuery>),
    Failed(RebuildError),
}

pub(crate) fn update_pane_mode(stores: &mut Stores, pane: PaneId) -> UpdatePaneMode {
    let Some(kind) = stores.modes.pane_tree_state(pane).map(|ts| ts.tree.kind()) else {
        return UpdatePaneMode::Unchanged;
    };
    match kind {
        ChooserKind::Tree(_) | ChooserKind::Buffer | ChooserKind::Client => {
            match rebuild_pane_tree(stores, pane) {
                Ok(()) => UpdatePaneMode::Updated,
                Err(RebuildError::Expand(ExpandError::NeedFacts(queries))) => {
                    UpdatePaneMode::NeedFacts(queries)
                }
                Err(err) => UpdatePaneMode::Failed(err),
            }
        }
        ChooserKind::Customize => UpdatePaneMode::Unchanged,
    }
}

fn build_tree_items(
    stores: &Stores,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<BuiltTreeItems, RebuildError> {
    let mut exp = TreeExpandContext::new(stores, resolved_facts);
    let built = match state.tree.kind() {
        ChooserKind::Tree(_) => {
            let (items, meta, mark) = build_session_tree_items(&mut exp, state, filter, line_map)?;
            BuiltTreeItems {
                items,
                meta,
                mark,
                fixes: Vec::new(),
            }
        }
        ChooserKind::Buffer => {
            let (items, meta, mark) = build_buffer_tree_items(&mut exp, state, filter, line_map)?;
            BuiltTreeItems {
                items,
                meta,
                mark,
                fixes: Vec::new(),
            }
        }
        ChooserKind::Client => {
            let (items, meta, mark) = build_client_tree_items(&mut exp, state, filter, line_map)?;
            BuiltTreeItems {
                items,
                meta,
                mark,
                fixes: Vec::new(),
            }
        }
        ChooserKind::Customize => build_customize_tree_items(&mut exp, state, filter)?,
    };
    if !exp.missing_queries.is_empty() {
        return Err(RebuildError::Expand(ExpandError::NeedFacts(
            exp.missing_queries,
        )));
    }
    Ok(built)
}

fn line_for_item(line_map: &[(ItemId, u32)], id: ItemId) -> Option<u32> {
    line_map
        .iter()
        .find(|&&(item_id, _)| item_id == id)
        .map(|&(_, line)| line)
}

fn session_item_id(id: SessionId) -> ItemId {
    ItemId::new((1u64 << 60) | u64::from(id.raw()))
}

pub(super) fn window_item_id(session: SessionId, link_index: u32) -> ItemId {
    ItemId::new((2u64 << 60) | (u64::from(session.raw()) << 30) | u64::from(link_index))
}

pub(super) fn pane_item_id(session: SessionId, pane: PaneId) -> ItemId {
    ItemId::new((3u64 << 60) | (u64::from(session.raw()) << 30) | u64::from(pane.raw()))
}

fn build_session_tree_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
) -> Result<(Vec<ItemInput>, Vec<(ItemId, TreeMeta)>, Option<InitialMark>), RebuildError> {
    let stores = exp.stores;
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    let current_group = state
        .source_fs
        .session
        .and_then(|sid| stores.state.session_group_of(sid))
        .map(<[u8]>::to_vec);
    let mut seen_groups: Vec<Vec<u8>> = Vec::new();
    let mut items = Vec::new();
    let mut meta = Vec::new();
    for sid in sessions {
        let Some(sess) = stores.state.session(sid) else {
            continue;
        };
        if state.squash_groups
            && let Some(group) = stores.state.session_group_of(sid)
        {
            if current_group.as_deref() == Some(group) {
                if state.source_fs.session != Some(sid) {
                    continue;
                }
            } else if seen_groups.iter().any(|g| g.as_slice() == group) {
                continue;
            } else {
                seen_groups.push(group.to_vec());
            }
        }
        let activity_usec = stores
            .state
            .session_activity(sid)
            .map_or(0, activity_stamp_to_usec);
        build_one_session_items(
            exp,
            state,
            filter,
            line_map,
            sid,
            sess.name,
            activity_usec,
            &mut items,
            &mut meta,
        )?;
    }
    let mark = compute_tree_initial_mark(stores, state);
    Ok((items, meta, mark))
}

fn activity_stamp_to_usec(stamp: multiplexer_state::ActivityStamp) -> u64 {
    let sec = u64::try_from(stamp.sec.max(0)).unwrap_or(0);
    let usec = u64::try_from(stamp.usec.max(0)).unwrap_or(0);
    sec.saturating_mul(1_000_000).saturating_add(usec)
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds session, window, and pane items for one session"
)]
fn build_one_session_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
    sid: SessionId,
    session_name: &[u8],
    activity_usec: u64,
    items: &mut Vec<ItemInput>,
    meta: &mut Vec<(ItemId, TreeMeta)>,
) -> Result<(), RebuildError> {
    let stores = exp.stores;
    let sess_item_id = session_item_id(sid);
    let s_target = FormatTarget::from_defaults(&stores.state, Some(sid), None, None);
    let s_text = exp
        .expand_pane_tagged(&state.format, s_target)?
        .unwrap_or_default();
    let s_shortcut = resolve_item_shortcut(
        exp,
        state,
        s_target.with_line(line_for_item(line_map, sess_item_id)),
    )?;
    let mut links = Vec::new();
    let active_window = collect_session_preview_slots(stores, sid, &mut links)
        .and_then(|slots| u32::try_from(slots.current).ok())
        .unwrap_or(0);
    let window_count = u32::try_from(links.len()).unwrap_or(u32::MAX);
    let start_items_len = items.len();
    let start_meta_len = meta.len();
    let s_item = TreeItem::Session {
        session_id: sid.raw(),
        name: session_name.to_vec(),
        window_count,
        active_window,
    };
    items.push(ItemInput {
        id: sess_item_id,
        parent: None,
        name: session_name.to_vec(),
        text: Some(s_text),
        search_text: vec![session_name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: s_shortcut,
        sort_keys: SortKeys::Session {
            id: sid.raw(),
            creation: u64::from(sid.raw()),
            activity: activity_usec,
            name: session_name.to_vec(),
        },
        payload: ItemPayload::Tree(s_item.clone()),
    });
    meta.push((sess_item_id, TreeMeta::Tree(s_item)));

    let mut matched_windows = 0u32;
    for link in links {
        if build_one_window_items(
            exp,
            state,
            filter,
            line_map,
            sid,
            session_name,
            link.index,
            link.window,
            sess_item_id,
            items,
            meta,
        )? {
            matched_windows += 1;
        }
    }
    if matched_windows == 0 {
        items.truncate(start_items_len);
        meta.truncate(start_meta_len);
    }
    Ok(())
}

fn window_preview_slot_counts(
    stores: &Stores,
    state: &TreeModeState,
    window_id: WindowId,
    fallback_panes: u32,
) -> (u32, u32) {
    let hidden_host = state.hide_preview_this_pane.then(|| {
        state
            .source_fs
            .pane
            .and_then(|hp| stores.state.pane(hp).map(|p| (p.window, hp)))
    });
    let mut preview_panes = Vec::new();
    match collect_window_preview_slots(stores, window_id, hidden_host.flatten(), &mut preview_panes)
    {
        Some(slots) => (
            u32::try_from(preview_panes.len()).unwrap_or(u32::MAX),
            u32::try_from(slots.current).unwrap_or(u32::MAX),
        ),
        None => (fallback_panes, 0),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds window and pane items under one session"
)]
fn build_one_window_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
    sid: SessionId,
    session_name: &[u8],
    link_index: u32,
    window_id: WindowId,
    parent_id: ItemId,
    items: &mut Vec<ItemInput>,
    meta: &mut Vec<(ItemId, TreeMeta)>,
) -> Result<bool, RebuildError> {
    let stores = exp.stores;
    let Some(win) = stores.state.window(window_id) else {
        return Ok(false);
    };
    let w_id = window_item_id(sid, link_index);
    let w_target = FormatTarget::from_defaults(&stores.state, Some(sid), Some(link_index), None);
    let w_text = exp
        .expand_pane_tagged(&state.format, w_target)?
        .unwrap_or_default();
    let w_shortcut = resolve_item_shortcut(
        exp,
        state,
        w_target.with_line(line_for_item(line_map, w_id)),
    )?;
    let start_items_len = items.len();
    let start_meta_len = meta.len();
    let (pane_count, active_pane) =
        window_preview_slot_counts(stores, state, window_id, win.pane_count);
    let w_item = TreeItem::Window {
        session_id: sid.raw(),
        session_name: session_name.to_vec(),
        window_index: link_index,
        pane_count,
        active_pane,
    };
    items.push(ItemInput {
        id: w_id,
        parent: Some(parent_id),
        name: link_index.to_string().into_bytes(),
        text: Some(w_text),
        search_text: vec![win.name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: None,
        align: Some(Align::Right),
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: w_shortcut,
        sort_keys: SortKeys::Window {
            index: link_index,
            creation: u64::from(window_id.raw()),
            activity: stores.alerts.window_activity_ms(window_id).unwrap_or(0),
            width: win.width,
            height: win.height,
            name: win.name.to_vec(),
        },
        payload: ItemPayload::Tree(w_item.clone()),
    });
    meta.push((w_id, TreeMeta::Tree(w_item)));

    let matched_panes = build_window_pane_items(
        exp,
        state,
        filter,
        line_map,
        sid,
        session_name,
        link_index,
        window_id,
        w_id,
        items,
        meta,
    )?;
    if matched_panes == 0 {
        items.truncate(start_items_len);
        meta.truncate(start_meta_len);
        return Ok(false);
    }
    Ok(true)
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds pane items under one window"
)]
fn build_window_pane_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
    sid: SessionId,
    session_name: &[u8],
    link_index: u32,
    window_id: WindowId,
    w_id: ItemId,
    items: &mut Vec<ItemInput>,
    meta: &mut Vec<(ItemId, TreeMeta)>,
) -> Result<u32, RebuildError> {
    let stores = exp.stores;
    let mut panes = Vec::new();
    stores.state.collect_window_panes(window_id, &mut panes);
    let mut matched_panes = 0u32;
    for pid in panes {
        let p_target =
            FormatTarget::from_defaults(&stores.state, Some(sid), Some(link_index), Some(pid));
        if !build_window_pane_items_filter(exp, filter, p_target)? {
            continue;
        }
        matched_panes += 1;
        if state.hide_preview_this_pane && state.source_fs.pane == Some(pid) {
            continue;
        }
        let Some(pane_detail) = stores.state.pane_detail(pid) else {
            continue;
        };
        let p_id = pane_item_id(sid, pid);
        let p_text = exp
            .expand_pane_tagged(&state.format, p_target)?
            .unwrap_or_default();
        let p_shortcut = resolve_item_shortcut(
            exp,
            state,
            p_target.with_line(line_for_item(line_map, p_id)),
        )?;
        let p_meta = stores.pane_meta(pid);
        let title = p_meta.map_or(&[][..], |m| m.title.as_slice()).to_vec();
        let search_cmd = p_meta
            .map_or(&[][..], |m| m.current_command.as_slice())
            .to_vec();
        let p_item = TreeItem::Pane {
            session_id: sid.raw(),
            session_name: session_name.to_vec(),
            window_index: link_index,
            pane_id: pid.raw(),
            pane_index: pane_detail.index,
        };
        items.push(ItemInput {
            id: p_id,
            parent: Some(w_id),
            name: pane_detail.index.to_string().into_bytes(),
            text: Some(p_text),
            search_text: if search_cmd.is_empty() {
                vec![title.clone()]
            } else {
                vec![search_cmd]
            },
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: Some(Align::Right),
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: p_shortcut,
            sort_keys: SortKeys::Pane {
                index: pane_detail.index,
                id: pid.raw(),
                active_point: u64::from(pane_detail.active_point),
                width: pane_detail.raw.width,
                height: pane_detail.raw.height,
                z_index: stores.state.pane_z_index(window_id, pid).unwrap_or(0),
                title,
            },
            payload: ItemPayload::Tree(p_item.clone()),
        });
        meta.push((p_id, TreeMeta::Tree(p_item)));
    }
    Ok(matched_panes)
}

fn build_window_pane_items_filter(
    exp: &mut TreeExpandContext<'_>,
    filter: Option<&[u8]>,
    target: FormatTarget<'_>,
) -> Result<bool, RebuildError> {
    let Some(filter_tpl) = filter else {
        return Ok(true);
    };
    Ok(exp
        .expand(filter_tpl, target)?
        .is_some_and(|expanded| format_is_true(&expanded)))
}

fn resolve_item_shortcut(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    target: FormatTarget<'_>,
) -> Result<Option<KeyCode>, RebuildError> {
    let Some(kf) = state.key_format.as_deref() else {
        return Ok(None);
    };
    if kf.is_empty() {
        return Ok(Some(KeyCode::NONE));
    }
    let Some(expanded) = exp.expand(kf, target)? else {
        return Ok(None);
    };
    match KeyCode::parse(&expanded) {
        KeyParse::Key(code) => Ok(Some(code)),
        KeyParse::Unknown => Ok(Some(KeyCode::UNKNOWN)),
    }
}

fn compute_tree_initial_mark(stores: &Stores, state: &TreeModeState) -> Option<InitialMark> {
    let sid = state.source_fs.session?;
    let link = state.source_fs.link?;
    let pid = state.source_fs.pane?;
    let pane_count = stores
        .state
        .window_link(link.session, link.index)
        .and_then(|wl| stores.state.window(wl.window))
        .map_or(1, |w| w.pane_count);
    Some(InitialMark::TreeStart {
        session: session_item_id(sid),
        window: window_item_id(sid, link.index),
        pane: pane_item_id(sid, pid),
        window_pane_count: pane_count,
    })
}

fn build_buffer_tree_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
) -> Result<(Vec<ItemInput>, Vec<(ItemId, TreeMeta)>, Option<InitialMark>), RebuildError> {
    let stores = exp.stores;
    let mut items = Vec::new();
    let mut meta = Vec::new();
    for buf in stores.buffers.walk() {
        let target = FormatTarget::from_find_state(&stores.state, &state.source_fs, None)
            .with_buffer(Some(buf.name));
        if let Some(filter_tpl) = filter {
            let Some(expanded) = exp.expand(filter_tpl, target)? else {
                continue;
            };
            if !format_is_true(&expanded) {
                continue;
            }
        }
        let id = ItemId::new((4u64 << 60) | u64::from(buf.order));
        let text = exp.expand(&state.format, target)?.unwrap_or_default();
        let shortcut =
            resolve_item_shortcut(exp, state, target.with_line(line_for_item(line_map, id)))?;
        items.push(ItemInput {
            id,
            parent: None,
            name: buf.name.to_vec(),
            text: Some(text),
            search_text: vec![buf.name.to_vec(), buf.data.to_vec()],
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut,
            sort_keys: SortKeys::Buffer {
                order: buf.order,
                size: u64::try_from(buf.data.len()).unwrap_or(u64::MAX),
                name: buf.name.to_vec(),
            },
            payload: ItemPayload::Buffer {
                name: buf.name.to_vec(),
            },
        });
        meta.push((id, TreeMeta::Buffer(buf.name.to_vec())));
    }
    Ok((items, meta, Some(InitialMark::First)))
}

fn build_client_tree_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    line_map: &[(ItemId, u32)],
) -> Result<(Vec<ItemInput>, Vec<(ItemId, TreeMeta)>, Option<InitialMark>), RebuildError> {
    let stores = exp.stores;
    let mut client_ids = Vec::new();
    stores.state.collect_clients(&mut client_ids);
    let mut items = Vec::new();
    let mut meta = Vec::new();
    for cid in client_ids {
        if !client_visible_in_chooser(stores, cid) {
            continue;
        }
        let Some(client) = stores.state.client(cid) else {
            continue;
        };
        let Some(sid) = client.session else {
            continue;
        };
        let target = FormatTarget::from_defaults(&stores.state, Some(sid), None, None)
            .with_client(Some(cid));
        if let Some(filter_tpl) = filter {
            let Some(expanded) = exp.expand(filter_tpl, target)? else {
                continue;
            };
            if !format_is_true(&expanded) {
                continue;
            }
        }
        let id = ItemId::new((5u64 << 60) | u64::from(cid.raw()));
        let text = exp.expand(&state.format, target)?.unwrap_or_default();
        let shortcut =
            resolve_item_shortcut(exp, state, target.with_line(line_for_item(line_map, id)))?;
        let cmeta = stores.client_meta(cid);
        items.push(ItemInput {
            id,
            parent: None,
            name: client.name.to_vec(),
            text: Some(text),
            search_text: vec![client.name.to_vec()],
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut,
            sort_keys: SortKeys::Client {
                width: cmeta.map_or(80, |m| m.width),
                height: cmeta.map_or(24, |m| m.height),
                creation: u64::from(cid.raw()),
                activity: activity_stamp_to_usec(client.activity),
                name: client.name.to_vec(),
            },
            payload: ItemPayload::Client {
                tty_name: client.tty.to_vec(),
            },
        });
        meta.push((id, TreeMeta::Client { id: cid }));
    }
    Ok((items, meta, Some(InitialMark::First)))
}
