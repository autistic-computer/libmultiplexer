use std::collections::BTreeMap;

use multiplexer_modes::tree::{
    CustomizeItem, CustomizeKeyField, CustomizeOption, CustomizeOptionKind, CustomizeScope,
    CustomizeSection, DrawAsParent, ExpandState, InitialMark, ItemId, ItemInput, ItemPayload,
    SortKeys, TagPolicy, WINDOW_CUSTOMIZE_DEFAULT_FORMAT,
};
use multiplexer_options::{
    Node as OptNode, OptionEntry, OptionStore, OptionType, PaneId as OptPaneId,
    SessionId as OptSessionId, WindowId as OptWindowId,
};
use multiplexer_state::{
    PaneId,
    environment::{self, SessionKey, Visibility},
    find::FindState,
    keys::{
        DEFAULT_PREFIX, ListRequest, ListSink, NotesFilter, Repeat, SingleMode,
        SortDirection as KeySortDirection,
    },
};
use multiplexer_text::key::{KeyCode, KeyParse};

use crate::{commands::prefixed, stores::Stores, variables::FormatTarget};

use super::templates::format_is_true;
use super::tree_items::{BuiltTreeItems, RebuildError, TreeExpandContext, push_unique_fix};
use super::{
    DIFF_CUSTOMIZE_KEY_NOTE_LEAK, DIFF_CUSTOMIZE_OPTION_VALUE_LEAK,
    DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV, KeyStepResult, PaneMode, TreeMeta, TreeModeState,
};

struct LastCustomizeOption {
    name: Vec<u8>,
    is_global: bool,
    is_array: bool,
    is_table_hook: bool,
    is_monitor: bool,
    scope_text: Vec<u8>,
    unit: Vec<u8>,
    monitor_text: Vec<u8>,
    value: Option<Vec<u8>>,
}

struct CustomizeBuildState<'a, 'b, 'c> {
    exp: &'b mut TreeExpandContext<'a>,
    state: &'c TreeModeState,
    filter: Option<&'c [u8]>,
    hide_global: bool,
    hide_default: bool,
    next_id: u64,
    items: Vec<ItemInput>,
    meta: Vec<(ItemId, TreeMeta)>,
    fixes: Vec<&'static str>,
    check_leaks: bool,
    last_option_value: Option<Vec<u8>>,
    last_option_snapshot: Option<LastCustomizeOption>,
}

pub(super) fn build_customize_tree_items(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
) -> Result<BuiltTreeItems, RebuildError> {
    let target = FormatTarget::from_find_state(&exp.stores.state, &state.source_fs, None);
    let _ = exp.expand(&state.format, target)?;
    if let Some(filter_tpl) = filter {
        let _ = exp.expand(filter_tpl, target)?;
    }
    let check_leaks =
        filter.is_some() || state.format.as_slice() != WINDOW_CUSTOMIZE_DEFAULT_FORMAT;
    let mut b = CustomizeBuildState {
        exp,
        state,
        filter,
        hide_global: state.tree.hide_global(),
        hide_default: state.tree.hide_default(),
        next_id: 1,
        items: Vec::new(),
        meta: Vec::new(),
        fixes: Vec::new(),
        check_leaks,
        last_option_value: None,
        last_option_snapshot: None,
    };
    build_customize_option_sections(&mut b)?;
    if !b.hide_default {
        build_customize_env_sections(&mut b)?;
    }
    build_customize_key_sections(
        b.exp,
        state,
        filter,
        &mut b.next_id,
        &mut b.items,
        &mut b.meta,
        &mut b.fixes,
    )?;
    Ok(BuiltTreeItems {
        items: b.items,
        meta: b.meta,
        mark: Some(InitialMark::First),
        fixes: b.fixes,
    })
}

fn build_customize_option_sections(
    b: &mut CustomizeBuildState<'_, '_, '_>,
) -> Result<(), RebuildError> {
    let mut session_nodes = vec![(CustomizeScope::GlobalSession, OptNode::GlobalSession)];
    if let Some(sid) = b.state.source_fs.session {
        session_nodes.push((
            CustomizeScope::Session,
            OptNode::Session(OptSessionId(sid.raw())),
        ));
    }
    let mut window_nodes = vec![(CustomizeScope::GlobalWindow, OptNode::GlobalWindow)];
    if let Some(wid) = b.state.source_fs.window {
        window_nodes.push((
            CustomizeScope::Window,
            OptNode::Window(OptWindowId(wid.raw())),
        ));
    }
    if let Some(pid) = b.state.source_fs.pane {
        window_nodes.push((CustomizeScope::Pane, OptNode::Pane(OptPaneId(pid.raw()))));
    }
    let sections: [(&[u8], CustomizeSection, &[(CustomizeScope, OptNode)], bool); 5] = [
        (
            b"Server Options",
            CustomizeSection::ServerOptions,
            &[(CustomizeScope::Server, OptNode::Server)],
            false,
        ),
        (
            b"Session Options",
            CustomizeSection::SessionOptions,
            &session_nodes,
            false,
        ),
        (
            b"Window & Pane Options",
            CustomizeSection::WindowPaneOptions,
            &window_nodes,
            false,
        ),
        (
            b"Session Hooks",
            CustomizeSection::SessionHooks,
            &session_nodes,
            true,
        ),
        (
            b"Window & Pane Hooks",
            CustomizeSection::WindowPaneHooks,
            &window_nodes,
            true,
        ),
    ];
    for (title, section, nodes, hooks_only) in sections {
        build_customize_option_section(b, title, section, nodes, hooks_only)?;
    }
    Ok(())
}

fn build_customize_env_sections(
    b: &mut CustomizeBuildState<'_, '_, '_>,
) -> Result<(), RebuildError> {
    let global_env = b.exp.stores.environment.global();
    build_customize_env_section(
        b,
        b"Global Environment",
        CustomizeSection::GlobalEnvironment,
        CustomizeScope::GlobalEnvironment,
        global_env,
    )?;
    if let Some(sid) = b.state.source_fs.session
        && let Some(env) = b.exp.stores.environment.session(SessionKey::new(sid.raw()))
    {
        build_customize_env_section(
            b,
            b"Session Environment",
            CustomizeSection::SessionEnvironment,
            CustomizeScope::SessionEnvironment,
            env,
        )?;
    }
    Ok(())
}

fn build_customize_option_section(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    title: &[u8],
    section: CustomizeSection,
    nodes: &[(CustomizeScope, OptNode)],
    hooks_only: bool,
) -> Result<(), RebuildError> {
    let sec_id = ItemId::new(b.next_id);
    b.next_id += 1;
    let sec_start_items = b.items.len();
    let sec_start_meta = b.meta.len();
    let sec_item = CustomizeItem::Section(section);
    b.items.push(ItemInput {
        id: sec_id,
        parent: None,
        name: title.to_vec(),
        text: None,
        search_text: vec![title.to_vec()],
        tag_policy: TagPolicy::Disabled,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(sec_item.clone()),
    });
    b.meta.push((sec_id, TreeMeta::Customize(sec_item)));

    let names = collect_option_names(&b.exp.stores.options, nodes);
    let mut added = 0u32;
    for opt_name in names {
        added += push_customize_option_entry(b, sec_id, nodes, &opt_name, hooks_only)?;
    }
    if b.hide_default && added == 0 {
        b.items.truncate(sec_start_items);
        b.meta.truncate(sec_start_meta);
    }
    Ok(())
}

fn collect_option_names(
    options: &OptionStore,
    nodes: &[(CustomizeScope, OptNode)],
) -> Vec<Vec<u8>> {
    let mut user_names: Vec<Vec<u8>> = Vec::new();
    let mut builtin_names: Vec<Vec<u8>> = Vec::new();
    for &(_, node) in nodes {
        if let Some(tree) = options.tree(node) {
            for entry in tree.entries() {
                let name = entry.name.as_bytes();
                let dst = if name.starts_with(b"@") {
                    &mut user_names
                } else {
                    &mut builtin_names
                };
                if !dst.iter().any(|n| n.as_slice() == name) {
                    dst.push(name.to_vec());
                }
            }
        }
    }
    user_names.extend(builtin_names);
    user_names
}

const fn customize_bool_digit(value: bool) -> &'static [u8] {
    if value { b"1" } else { b"0" }
}

fn customize_scope_text(stores: &Stores, scope: CustomizeScope, fs: &FindState) -> Vec<u8> {
    match scope {
        CustomizeScope::Pane => {
            let idx = fs
                .pane
                .and_then(|pid| stores.state.pane(pid))
                .map_or(0, |p| p.index);
            format!("pane {idx}").into_bytes()
        }
        CustomizeScope::Session | CustomizeScope::SessionEnvironment => {
            let name = fs
                .session
                .and_then(|sid| stores.state.session(sid))
                .map_or(&[][..], |s| s.name);
            prefixed(b"session ", name)
        }
        CustomizeScope::Window => {
            let idx = fs.link.map_or(0, |l| l.index);
            format!("window {idx}").into_bytes()
        }
        CustomizeScope::Server
        | CustomizeScope::GlobalSession
        | CustomizeScope::GlobalWindow
        | CustomizeScope::GlobalEnvironment => Vec::new(),
    }
}

struct CustomizeOptionMeta<'a> {
    owner_scope: CustomizeScope,
    is_global: bool,
    is_array: bool,
    is_table_hook: bool,
    is_monitor: bool,
    is_any_hook: bool,
    scope_text: Vec<u8>,
    unit: &'a [u8],
    monitor_text: Vec<u8>,
}

fn customize_option_locals<'a>(
    meta: &'a CustomizeOptionMeta<'a>,
    name: &'a [u8],
    value: Option<&'a [u8]>,
) -> Vec<(&'static [u8], &'a [u8])> {
    let mut locals: Vec<(&'static [u8], &'a [u8])> = Vec::with_capacity(12);
    locals.push((b"is_option", b"1"));
    locals.push((b"is_key", b"0"));
    locals.push((b"is_environment", b"0"));
    locals.push((b"option_name", name));
    locals.push((b"option_is_global", customize_bool_digit(meta.is_global)));
    locals.push((b"option_is_array", customize_bool_digit(meta.is_array)));
    locals.push((b"option_is_hook", customize_bool_digit(meta.is_table_hook)));
    locals.push((b"option_is_monitor", customize_bool_digit(meta.is_monitor)));
    locals.push((b"option_scope", &meta.scope_text));
    locals.push((b"option_unit", meta.unit));
    locals.push((b"option_monitor", &meta.monitor_text));
    if let Some(val) = value {
        locals.push((b"option_value", val));
    }
    locals
}

fn prepare_customize_option<'a>(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    owner_scope: CustomizeScope,
    owner_node: OptNode,
    entry: &'a OptionEntry,
    opt_name: &[u8],
    hooks_only: bool,
    target: FormatTarget<'_>,
) -> Result<Option<(CustomizeOptionMeta<'a>, Vec<u8>)>, RebuildError> {
    let is_table_hook = entry.spec().is_some_and(|s| s.flags.is_hook());
    let monitor_spec = b.exp.stores.hooks.monitor_spec(owner_node, opt_name);
    let is_monitor = monitor_spec.is_some();
    let is_user_hook =
        opt_name.starts_with(b"@") && b.exp.stores.options.is_user_hook_registered(opt_name);
    let is_any_hook = is_table_hook || is_monitor || is_user_hook;
    if is_any_hook != hooks_only {
        return Ok(None);
    }
    let is_global = matches!(
        owner_scope,
        CustomizeScope::Server | CustomizeScope::GlobalSession | CustomizeScope::GlobalWindow
    );
    if (b.hide_global && is_global) || (b.hide_default && is_global && !entry.name.is_user()) {
        return Ok(None);
    }
    let is_array = entry.is_array();
    let mut val_bytes = Vec::new();
    if !is_array {
        let _ = entry.format_into(None, false, &mut val_bytes);
    }
    let meta = CustomizeOptionMeta {
        owner_scope,
        is_global,
        is_array,
        is_table_hook,
        is_monitor,
        is_any_hook,
        scope_text: customize_scope_text(b.exp.stores, owner_scope, &b.state.source_fs),
        unit: entry.spec().and_then(|s| s.unit).unwrap_or(b""),
        monitor_text: monitor_spec
            .map_or_else(Vec::new, crate::hooks::HookMonitorSpec::to_option_value),
    };
    record_last_customize_option(
        b,
        &meta,
        opt_name,
        (!is_array).then_some(val_bytes.as_slice()),
    );
    if let Some(filter_tpl) = b.filter {
        let val_opt = (!is_array).then_some(val_bytes.as_slice());
        let locals = customize_option_locals(&meta, opt_name, val_opt);
        let Some(expanded) = b.exp.expand_with_locals(filter_tpl, target, &locals)? else {
            return Ok(None);
        };
        let fresh = FilterOutcome::from_matched(format_is_true(&expanded));
        check_array_parent_option_value_leak(b, &meta, opt_name, filter_tpl, target, fresh)?;
        if fresh == FilterOutcome::Filtered {
            return Ok(None);
        }
    }
    Ok(Some((meta, val_bytes)))
}

fn record_last_customize_option(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    meta: &CustomizeOptionMeta<'_>,
    opt_name: &[u8],
    value: Option<&[u8]>,
) {
    if !b.check_leaks {
        return;
    }
    if let Some(val) = value {
        b.last_option_value = Some(val.to_vec());
    }
    b.last_option_snapshot = Some(LastCustomizeOption {
        name: opt_name.to_vec(),
        is_global: meta.is_global,
        is_array: meta.is_array,
        is_table_hook: meta.is_table_hook,
        is_monitor: meta.is_monitor,
        scope_text: meta.scope_text.clone(),
        unit: meta.unit.to_vec(),
        monitor_text: meta.monitor_text.clone(),
        value: b.last_option_value.clone(),
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterOutcome {
    Matched,
    Filtered,
}

impl FilterOutcome {
    const fn from_matched(matched: bool) -> Self {
        if matched {
            Self::Matched
        } else {
            Self::Filtered
        }
    }
}

fn check_array_parent_option_value_leak(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    meta: &CustomizeOptionMeta<'_>,
    opt_name: &[u8],
    filter_tpl: &[u8],
    target: FormatTarget<'_>,
    fresh: FilterOutcome,
) -> Result<(), RebuildError> {
    if !meta.is_array || !b.check_leaks || b.fixes.contains(&DIFF_CUSTOMIZE_OPTION_VALUE_LEAK) {
        return Ok(());
    }
    let Some(stale_val) = b.last_option_value.as_deref() else {
        return Ok(());
    };
    let stale_locals = customize_option_locals(meta, opt_name, Some(stale_val));
    let stale = FilterOutcome::from_matched(
        b.exp
            .expand_with_locals(filter_tpl, target, &stale_locals)?
            .is_some_and(|exp| format_is_true(&exp)),
    );
    if stale != fresh {
        push_unique_fix(&mut b.fixes, DIFF_CUSTOMIZE_OPTION_VALUE_LEAK);
    }
    Ok(())
}

fn customize_option_kind(entry: &OptionEntry) -> CustomizeOptionKind {
    match entry.spec().map(|s| s.option_type) {
        Some(OptionType::Flag) => CustomizeOptionKind::Flag,
        Some(OptionType::Choice) => CustomizeOptionKind::Choice,
        _ => CustomizeOptionKind::Editable,
    }
}

fn push_customize_option_entry(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    sec_id: ItemId,
    nodes: &[(CustomizeScope, OptNode)],
    opt_name: &[u8],
    hooks_only: bool,
) -> Result<u32, RebuildError> {
    let Some((owner_scope, owner_node, entry)) =
        resolve_customize_option(&b.exp.stores.options, nodes, opt_name)
    else {
        return Ok(0);
    };
    let target = FormatTarget::from_find_state(&b.exp.stores.state, &b.state.source_fs, None);
    let Some((opt_meta, val_bytes)) = prepare_customize_option(
        b,
        owner_scope,
        owner_node,
        entry,
        opt_name,
        hooks_only,
        target,
    )?
    else {
        return Ok(0);
    };
    let has_pane_scope = entry.spec().is_some_and(|s| s.scopes.is_pane());
    let opt_id = ItemId::new(b.next_id);
    b.next_id += 1;
    let text = if opt_meta.is_array {
        None
    } else {
        let locals = customize_option_locals(&opt_meta, opt_name, Some(val_bytes.as_slice()));
        Some(
            b.exp
                .expand_with_locals(&b.state.format, target, &locals)?
                .unwrap_or_default(),
        )
    };
    let citem = CustomizeItem::Option(CustomizeOption {
        name: opt_name.to_vec(),
        array_key: None,
        scope: opt_meta.owner_scope,
        kind: customize_option_kind(entry),
        is_array: opt_meta.is_array,
        is_hook: opt_meta.is_any_hook,
        has_pane_scope,
        value: val_bytes,
    });
    b.items.push(ItemInput {
        id: opt_id,
        parent: Some(sec_id),
        name: opt_name.to_vec(),
        text,
        search_text: vec![opt_name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(citem.clone()),
    });
    b.meta.push((opt_id, TreeMeta::Customize(citem)));
    let mut added = 1u32;
    if opt_meta.is_array {
        added += push_customize_array_items(
            b,
            opt_id,
            opt_name,
            entry,
            &opt_meta,
            has_pane_scope,
            target,
        )?;
    }
    Ok(added)
}

fn push_customize_array_items(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    opt_id: ItemId,
    opt_name: &[u8],
    entry: &OptionEntry,
    opt_meta: &CustomizeOptionMeta<'_>,
    has_pane_scope: bool,
    target: FormatTarget<'_>,
) -> Result<u32, RebuildError> {
    let mut added = 0u32;
    for arr in entry.array_items() {
        let mut key_bytes = Vec::new();
        arr.key.write_into(&mut key_bytes);
        let mut arr_val = Vec::new();
        let _ = arr.value.format_into(entry.spec(), false, &mut arr_val);
        let mut arr_name = Vec::with_capacity(opt_name.len() + key_bytes.len() + 2);
        arr_name.extend_from_slice(opt_name);
        arr_name.push(b'[');
        arr_name.extend_from_slice(&key_bytes);
        arr_name.push(b']');
        let arr_id = ItemId::new(b.next_id);
        b.next_id += 1;
        record_last_customize_option(b, opt_meta, &arr_name, Some(arr_val.as_slice()));
        let locals = customize_option_locals(opt_meta, &arr_name, Some(arr_val.as_slice()));
        let arr_text = b
            .exp
            .expand_with_locals(&b.state.format, target, &locals)?
            .unwrap_or_default();
        let arr_item = CustomizeItem::Option(CustomizeOption {
            name: opt_name.to_vec(),
            array_key: Some(key_bytes),
            scope: opt_meta.owner_scope,
            kind: CustomizeOptionKind::Editable,
            is_array: true,
            is_hook: opt_meta.is_any_hook,
            has_pane_scope,
            value: arr_val,
        });
        b.items.push(ItemInput {
            id: arr_id,
            parent: Some(opt_id),
            name: arr_name.clone(),
            text: Some(arr_text),
            search_text: vec![arr_name],
            tag_policy: TagPolicy::Allowed,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::SelfItem,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(arr_item.clone()),
        });
        b.meta.push((arr_id, TreeMeta::Customize(arr_item)));
        added += 1;
    }
    Ok(added)
}

fn resolve_customize_option<'a>(
    options: &'a OptionStore,
    nodes: &[(CustomizeScope, OptNode)],
    name: &[u8],
) -> Option<(CustomizeScope, OptNode, &'a OptionEntry)> {
    for &(scope, node) in nodes.iter().rev() {
        if let Some(entry) = options.get_only(node, name) {
            return Some((scope, node, entry));
        }
    }
    None
}

fn build_customize_env_section(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    title: &[u8],
    section: CustomizeSection,
    scope: CustomizeScope,
    env: &environment::Environment,
) -> Result<(), RebuildError> {
    let sec_id = ItemId::new(b.next_id);
    b.next_id += 1;
    let sec_item = CustomizeItem::Section(section);
    b.items.push(ItemInput {
        id: sec_id,
        parent: None,
        name: title.to_vec(),
        text: None,
        search_text: vec![title.to_vec()],
        tag_policy: TagPolicy::Disabled,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(sec_item.clone()),
    });
    b.meta.push((sec_id, TreeMeta::Customize(sec_item)));

    let target = FormatTarget::from_find_state(&b.exp.stores.state, &b.state.source_fs, None);
    let scope_text = customize_scope_text(b.exp.stores, scope, &b.state.source_fs);
    for entry in env.iter() {
        push_customize_env_entry(b, sec_id, scope, &scope_text, entry, target)?;
    }
    Ok(())
}

fn env_locals_with_stale_option<'a>(
    base: &[(&'a [u8], &'a [u8]); 9],
    stale: &'a LastCustomizeOption,
) -> Vec<(&'a [u8], &'a [u8])> {
    let mut out = Vec::with_capacity(18);
    out.extend_from_slice(base);
    out.push((b"option_name", stale.name.as_slice()));
    out.push((b"option_is_global", customize_bool_digit(stale.is_global)));
    out.push((b"option_is_array", customize_bool_digit(stale.is_array)));
    out.push((b"option_is_hook", customize_bool_digit(stale.is_table_hook)));
    out.push((b"option_is_monitor", customize_bool_digit(stale.is_monitor)));
    out.push((b"option_scope", stale.scope_text.as_slice()));
    out.push((b"option_unit", stale.unit.as_slice()));
    out.push((b"option_monitor", stale.monitor_text.as_slice()));
    if let Some(val) = stale.value.as_deref() {
        out.push((b"option_value", val));
    }
    out
}

fn push_customize_env_entry(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    sec_id: ItemId,
    scope: CustomizeScope,
    scope_text: &[u8],
    entry: environment::Entry<'_>,
    target: FormatTarget<'_>,
) -> Result<(), RebuildError> {
    let is_global = scope == CustomizeScope::GlobalEnvironment;
    let is_hidden = entry.visibility == Visibility::Hidden;
    let is_removed = entry.value.is_none();
    let val_slice = entry.value.unwrap_or(b"");
    let locals: [(&[u8], &[u8]); 9] = [
        (b"is_option", b"0"),
        (b"is_key", b"0"),
        (b"is_environment", b"1"),
        (b"environment_is_global", customize_bool_digit(is_global)),
        (b"environment_scope", scope_text),
        (b"environment_name", entry.name),
        (b"environment_hidden", customize_bool_digit(is_hidden)),
        (b"environment_removed", customize_bool_digit(is_removed)),
        (b"environment_value", val_slice),
    ];
    if let Some(filter_tpl) = b.filter {
        let Some(expanded) = b.exp.expand_with_locals(filter_tpl, target, &locals)? else {
            return Ok(());
        };
        let fresh = FilterOutcome::from_matched(format_is_true(&expanded));
        check_env_option_filter_leak(b, &locals, filter_tpl, target, fresh)?;
        if fresh == FilterOutcome::Filtered {
            return Ok(());
        }
    }
    let item_id = ItemId::new(b.next_id);
    b.next_id += 1;
    let value = entry.value.map(<[u8]>::to_vec);
    let (display_name, text) = if value.is_none() {
        (prefixed(b"-", entry.name), None)
    } else {
        let rendered = b
            .exp
            .expand_with_locals(&b.state.format, target, &locals)?
            .unwrap_or_default();
        check_env_option_format_leak(b, &locals, target, &rendered)?;
        (entry.name.to_vec(), Some(rendered))
    };
    let citem = CustomizeItem::Environment(multiplexer_modes::tree::CustomizeEnvironment {
        name: entry.name.to_vec(),
        scope,
        value,
    });
    b.items.push(ItemInput {
        id: item_id,
        parent: Some(sec_id),
        name: display_name,
        text,
        search_text: vec![entry.name.to_vec()],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(citem.clone()),
    });
    b.meta.push((item_id, TreeMeta::Customize(citem)));
    Ok(())
}

fn check_env_option_filter_leak(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    locals: &[(&[u8], &[u8]); 9],
    filter_tpl: &[u8],
    target: FormatTarget<'_>,
    fresh: FilterOutcome,
) -> Result<(), RebuildError> {
    if !b.check_leaks || b.fixes.contains(&DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV) {
        return Ok(());
    }
    let Some(ref stale_opt) = b.last_option_snapshot else {
        return Ok(());
    };
    let stale_locals = env_locals_with_stale_option(locals, stale_opt);
    let stale = FilterOutcome::from_matched(
        b.exp
            .expand_with_locals(filter_tpl, target, &stale_locals)?
            .is_some_and(|exp| format_is_true(&exp)),
    );
    if stale != fresh {
        push_unique_fix(&mut b.fixes, DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV);
    }
    Ok(())
}

fn check_env_option_format_leak(
    b: &mut CustomizeBuildState<'_, '_, '_>,
    locals: &[(&[u8], &[u8]); 9],
    target: FormatTarget<'_>,
    rendered: &[u8],
) -> Result<(), RebuildError> {
    if !b.check_leaks || b.fixes.contains(&DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV) {
        return Ok(());
    }
    let Some(ref stale) = b.last_option_snapshot else {
        return Ok(());
    };
    let stale_locals = env_locals_with_stale_option(locals, stale);
    let stale_rendered = b
        .exp
        .expand_with_locals(&b.state.format, target, &stale_locals)?
        .unwrap_or_default();
    if stale_rendered.as_slice() != rendered {
        push_unique_fix(&mut b.fixes, DIFF_CUSTOMIZE_OPTIONS_LEAK_TO_ENV);
    }
    Ok(())
}

fn collect_customize_key_tables(stores: &Stores) -> BTreeMap<Vec<u8>, Vec<(KeyCode, Vec<u8>)>> {
    let outcome = stores.keys.list_keys(ListRequest {
        table: None,
        key: None,
        notes_count: 0,
        notes_filter: NotesFilter::All,
        single: SingleMode::All,
        sort: None,
        direction: KeySortDirection::Forward,
        format: Some(b"#{key_table}\x1f#{key_string}"),
        prefix_override: None,
        global_prefix: DEFAULT_PREFIX,
        sink: ListSink::Output,
    });
    let mut by_table: BTreeMap<Vec<u8>, Vec<(KeyCode, Vec<u8>)>> = BTreeMap::new();
    let Ok(list_out) = outcome.result else {
        return by_table;
    };
    for line in list_out.lines {
        let Some(sep) = line.iter().position(|&b| b == 0x1f) else {
            continue;
        };
        let table = line[..sep].to_vec();
        let key_name = line[sep + 1..].to_vec();
        if let KeyParse::Key(code) = KeyCode::parse(&key_name) {
            by_table.entry(table).or_default().push((code, key_name));
        }
    }
    by_table
}

pub(super) fn record_pane_customize_fixes(stores: &Stores, pane: PaneId, step: &mut KeyStepResult) {
    if let Some(PaneMode::Tree(state)) = stores
        .modes
        .pane(pane)
        .and_then(|p| p.stack.last())
        .map(|entry| &entry.mode)
    {
        step.extend_differences(state.customize_fixes.iter().copied());
    }
}

fn build_customize_key_sections(
    exp: &mut TreeExpandContext<'_>,
    state: &TreeModeState,
    filter: Option<&[u8]>,
    next_id: &mut u64,
    items: &mut Vec<ItemInput>,
    meta: &mut Vec<(ItemId, TreeMeta)>,
    fixes: &mut Vec<&'static str>,
) -> Result<(), RebuildError> {
    let by_table = collect_customize_key_tables(exp.stores);
    let target = FormatTarget::from_find_state(&exp.stores.state, &state.source_fs, None);
    let check_key_note =
        filter.is_some() || state.format.as_slice() != WINDOW_CUSTOMIZE_DEFAULT_FORMAT;
    let mut ctx = CustomizeKeyBuildCtx {
        exp,
        state,
        filter,
        target,
        check_key_note,
        next_id,
        items,
        meta,
        fixes,
    };
    for (table, entries) in by_table {
        build_customize_key_table(&mut ctx, &table, &entries)?;
    }
    Ok(())
}

struct CustomizeKeyBuildCtx<'a, 'b, 'c> {
    exp: &'a mut TreeExpandContext<'b>,
    state: &'a TreeModeState,
    filter: Option<&'a [u8]>,
    target: FormatTarget<'c>,
    check_key_note: bool,
    next_id: &'a mut u64,
    items: &'a mut Vec<ItemInput>,
    meta: &'a mut Vec<(ItemId, TreeMeta)>,
    fixes: &'a mut Vec<&'static str>,
}

fn build_customize_key_table(
    ctx: &mut CustomizeKeyBuildCtx<'_, '_, '_>,
    table: &[u8],
    entries: &[(KeyCode, Vec<u8>)],
) -> Result<(), RebuildError> {
    let sec_id = ItemId::new(*ctx.next_id);
    *ctx.next_id += 1;
    let title = prefixed(b"Key Table - ", table);
    let sec_item = CustomizeItem::Section(CustomizeSection::KeyTable {
        table: table.to_vec(),
    });
    ctx.items.push(ItemInput {
        id: sec_id,
        parent: None,
        name: title.clone(),
        text: None,
        search_text: vec![title],
        tag_policy: TagPolicy::Disabled,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(sec_item.clone()),
    });
    ctx.meta.push((sec_id, TreeMeta::Customize(sec_item)));

    let mut last_key_note: Option<&[u8]> = None;
    for (code, key_name) in entries {
        push_customize_key_entry(ctx, table, sec_id, *code, key_name, &mut last_key_note)?;
    }
    Ok(())
}

fn push_customize_key_entry<'a>(
    ctx: &mut CustomizeKeyBuildCtx<'_, 'a, '_>,
    table: &[u8],
    sec_id: ItemId,
    code: KeyCode,
    key_name: &[u8],
    last_key_note: &mut Option<&'a [u8]>,
) -> Result<(), RebuildError> {
    let Some(binding) = ctx.exp.stores.keys.binding(table, code) else {
        return Ok(());
    };
    let mut locals: Vec<(&[u8], &[u8])> = Vec::with_capacity(5);
    locals.push((b"is_option", b"0"));
    locals.push((b"is_key", b"1"));
    locals.push((b"is_environment", b"0"));
    locals.push((b"key", key_name));
    if let Some(note) = binding.note {
        locals.push((b"key_note", note));
        *last_key_note = Some(note);
    }
    let stale_note = if ctx.check_key_note && binding.note.is_none() {
        *last_key_note
    } else {
        None
    };
    if let Some(filter_tpl) = ctx.filter {
        let Some(expanded) = ctx
            .exp
            .expand_with_locals(filter_tpl, ctx.target, &locals)?
        else {
            return Ok(());
        };
        let fresh = FilterOutcome::from_matched(format_is_true(&expanded));
        check_key_note_filter_leak(
            ctx.exp, &locals, stale_note, filter_tpl, ctx.target, fresh, ctx.fixes,
        )?;
        if fresh == FilterOutcome::Filtered {
            return Ok(());
        }
    }
    let display_name = ctx
        .exp
        .expand_with_locals(&ctx.state.format, ctx.target, &locals)?
        .unwrap_or_default();
    check_key_note_format_leak(
        ctx.exp,
        &locals,
        stale_note,
        &ctx.state.format,
        ctx.target,
        &display_name,
        ctx.fixes,
    )?;
    let mut command_text = Vec::new();
    crate::mode_views::write_binding_command_into(binding, &mut command_text);
    add_customize_key_item(
        table,
        code,
        key_name,
        display_name,
        &command_text,
        binding.note,
        binding.repeat,
        sec_id,
        ctx.next_id,
        ctx.items,
        ctx.meta,
    );
    Ok(())
}

fn check_key_note_filter_leak(
    exp: &mut TreeExpandContext<'_>,
    locals: &[(&[u8], &[u8])],
    stale_note: Option<&[u8]>,
    filter_tpl: &[u8],
    target: FormatTarget<'_>,
    fresh: FilterOutcome,
    fixes: &mut Vec<&'static str>,
) -> Result<(), RebuildError> {
    let Some(note) = stale_note else {
        return Ok(());
    };
    if fixes.contains(&DIFF_CUSTOMIZE_KEY_NOTE_LEAK) {
        return Ok(());
    }
    let mut stale_locals = locals.to_vec();
    stale_locals.push((b"key_note", note));
    let stale = FilterOutcome::from_matched(
        exp.expand_with_locals(filter_tpl, target, &stale_locals)?
            .is_some_and(|e| format_is_true(&e)),
    );
    if stale != fresh {
        push_unique_fix(fixes, DIFF_CUSTOMIZE_KEY_NOTE_LEAK);
    }
    Ok(())
}

fn check_key_note_format_leak(
    exp: &mut TreeExpandContext<'_>,
    locals: &[(&[u8], &[u8])],
    stale_note: Option<&[u8]>,
    format_tpl: &[u8],
    target: FormatTarget<'_>,
    rendered: &[u8],
    fixes: &mut Vec<&'static str>,
) -> Result<(), RebuildError> {
    let Some(note) = stale_note else {
        return Ok(());
    };
    if fixes.contains(&DIFF_CUSTOMIZE_KEY_NOTE_LEAK) {
        return Ok(());
    }
    let mut stale_locals = locals.to_vec();
    stale_locals.push((b"key_note", note));
    let stale_rendered = exp
        .expand_with_locals(format_tpl, target, &stale_locals)?
        .unwrap_or_default();
    if stale_rendered.as_slice() != rendered {
        push_unique_fix(fixes, DIFF_CUSTOMIZE_KEY_NOTE_LEAK);
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "adds key binding item and its three field children"
)]
fn add_customize_key_item(
    table: &[u8],
    code: KeyCode,
    key_name: &[u8],
    display_name: Vec<u8>,
    command: &[u8],
    note: Option<&[u8]>,
    repeat: Repeat,
    parent: ItemId,
    next_id: &mut u64,
    items: &mut Vec<ItemInput>,
    meta: &mut Vec<(ItemId, TreeMeta)>,
) {
    let key_id = ItemId::new(*next_id);
    *next_id += 1;
    let bind_item = CustomizeItem::KeyBinding {
        table: table.to_vec(),
        key: code,
        key_name: key_name.to_vec(),
        has_default: true,
    };
    items.push(ItemInput {
        id: key_id,
        parent: Some(parent),
        name: display_name.clone(),
        text: None,
        search_text: vec![display_name],
        tag_policy: TagPolicy::Allowed,
        initial_expanded: Some(ExpandState::Collapsed),
        align: None,
        draw_as_parent: DrawAsParent::SelfItem,
        shortcut: None,
        sort_keys: SortKeys::None,
        payload: ItemPayload::Customize(bind_item.clone()),
    });
    meta.push((key_id, TreeMeta::Customize(bind_item)));

    const FIELD_PREFIX: &[u8] = b"#[fg=themelightgrey]#[ignore]";
    let note_text = note.map_or_else(Vec::new, |n| prefixed(FIELD_PREFIX, n));
    let repeat_text = prefixed(
        FIELD_PREFIX,
        if repeat == Repeat::Yes { b"on" } else { b"off" },
    );
    let fields: [(&[u8], Vec<u8>, CustomizeKeyField); 3] = [
        (
            b"Command",
            prefixed(FIELD_PREFIX, command),
            CustomizeKeyField::Command(command.to_vec()),
        ),
        (
            b"Note",
            note_text,
            CustomizeKeyField::Note(note.map(<[u8]>::to_vec)),
        ),
        (b"Repeat", repeat_text, CustomizeKeyField::Repeat),
    ];
    for (label, text, field) in fields {
        let fid = ItemId::new(*next_id);
        *next_id += 1;
        let fitem = CustomizeItem::KeyField {
            table: table.to_vec(),
            key: code,
            key_name: key_name.to_vec(),
            field,
        };
        items.push(ItemInput {
            id: fid,
            parent: Some(key_id),
            name: label.to_vec(),
            text: Some(text),
            search_text: vec![label.to_vec()],
            tag_policy: TagPolicy::Disabled,
            initial_expanded: None,
            align: None,
            draw_as_parent: DrawAsParent::Parent,
            shortcut: None,
            sort_keys: SortKeys::None,
            payload: ItemPayload::Customize(fitem.clone()),
        });
        meta.push((fid, TreeMeta::Customize(fitem)));
    }
}
