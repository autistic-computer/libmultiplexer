use multiplexer_modes::tree::{CustomizeEditorTarget, ItemId};
use multiplexer_options::{
    OPTION_TABLE, PaneId as OptPaneId, SessionId as OptSessionId, Target as OptTarget,
    WindowId as OptWindowId,
};
use multiplexer_state::{ClientId, PaneId, SessionId, WindowId, find::FindState};

use crate::{
    clients,
    io::{ACTIVE_EDITORS_MAX, RedrawScope, RequestKind},
    stores::Stores,
};

use super::customize::{
    CustomizeErrorMode, customize_set_env, customize_set_key_command, customize_set_key_note,
    customize_set_option_with_shells,
};
use super::tree::find_tree_meta;
use super::tree_items::{apply_rebuild_error, rebuild_pane_tree};
use super::{
    EditorKind, KeyStepResult, PaneModeKind, PendingCustomizeShellCheck, PendingEditorStart,
    TreeMeta,
};

fn resolve_editor_context(
    stores: &Stores,
    client: ClientId,
    pane: PaneId,
) -> Option<(Option<ClientId>, SessionId, WindowId)> {
    let detail = stores.state.pane_detail(pane)?;
    let window = detail.window;
    let real_client = stores.state.client(client).map(|_| client);
    let session = real_client
        .and_then(|cid| stores.state.client(cid).and_then(|c| c.session))
        .or_else(|| stores.state.first_window_link(window).map(|l| l.session))?;
    Some((real_client, session, window))
}

pub(super) fn start_buffer_editor(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    id: ItemId,
    step: &mut KeyStepResult,
) {
    if stores.modes.is_pane_editing(pane) {
        return;
    }
    let Some(TreeMeta::Buffer(name)) = find_tree_meta(stores, pane, id) else {
        return;
    };
    let Some((order, contents)) = stores
        .buffers
        .get_name(&name)
        .map(|buf| (buf.order, buf.data.to_vec()))
    else {
        return;
    };
    let Some((real_client, session, window)) = resolve_editor_context(stores, client, pane) else {
        return;
    };
    if stores.state.window_modal_pane(window).is_some() {
        return;
    }
    if stores.modes.editing_pane_count() >= ACTIVE_EDITORS_MAX {
        step.error =
            Some(format!("too many active editors (max {ACTIVE_EDITORS_MAX})").into_bytes());
        return;
    }
    stores.modes.queue_editor_start(PendingEditorStart {
        client: real_client,
        chooser_pane: pane,
        session,
        window,
        kind: EditorKind::Buffer { name, order },
        contents,
    });
}

pub(super) fn start_customize_editor(
    stores: &mut Stores,
    client: ClientId,
    pane: PaneId,
    source_fs: FindState,
    target: CustomizeEditorTarget,
    step: &mut KeyStepResult,
) {
    if stores.modes.is_pane_editing(pane) {
        return;
    }
    let Some((real_client, session, window)) = resolve_editor_context(stores, client, pane) else {
        return;
    };
    if stores.state.window_modal_pane(window).is_some() {
        return;
    }
    if stores.modes.editing_pane_count() >= ACTIVE_EDITORS_MAX {
        step.error =
            Some(format!("too many active editors (max {ACTIVE_EDITORS_MAX})").into_bytes());
        return;
    }
    let initial = match &target {
        CustomizeEditorTarget::Option { value, .. }
        | CustomizeEditorTarget::KeyCommand { value, .. }
        | CustomizeEditorTarget::KeyNote { value, .. }
        | CustomizeEditorTarget::Environment { value, .. } => value.as_slice(),
    };
    let contents = if initial.is_empty() {
        b"\n".to_vec()
    } else {
        initial.to_vec()
    };
    stores.modes.queue_editor_start(PendingEditorStart {
        client: real_client,
        chooser_pane: pane,
        session,
        window,
        kind: EditorKind::Customize { target, source_fs },
        contents,
    });
}

fn apply_buffer_editor_result(
    stores: &mut Stores,
    chooser_pane: PaneId,
    name: &[u8],
    order: u32,
    contents: &[u8],
    step: &mut KeyStepResult,
) {
    let Some(old_no_trailing_nl) = stores
        .buffers
        .get_name(name)
        .filter(|buf| buf.order == order)
        .map(|buf| !buf.data.is_empty() && !buf.data.ends_with(b"\n"))
    else {
        return;
    };
    let mut slice = contents;
    if old_no_trailing_nl && slice.ends_with(b"\n") {
        slice = &slice[..slice.len() - 1];
    }
    if slice.is_empty() {
        return;
    }
    if let Ok(events) = stores.buffers.paste_replace_if_order(name, order, slice) {
        stores.push_buffer_events(events);
    }
    if stores.modes.pane_top_mode(chooser_pane) == Some(PaneModeKind::Buffer)
        && let Err(err) = rebuild_pane_tree(stores, chooser_pane)
    {
        apply_rebuild_error(err, chooser_pane, step);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies customize editor output with optional host-checked shells"
)]
fn apply_customize_editor_result(
    stores: &mut Stores,
    client: Option<ClientId>,
    chooser_pane: PaneId,
    target: CustomizeEditorTarget,
    source_fs: FindState,
    contents: &[u8],
    valid_shells: &[Vec<u8>],
    step: &mut KeyStepResult,
) {
    if stores.modes.pane_top_mode(chooser_pane) != Some(PaneModeKind::Customize) {
        return;
    }
    let trimmed = contents.strip_suffix(b"\n").unwrap_or(contents);
    let value = clients::c_string_prefix(trimmed);
    let opt_target = OptTarget {
        session: source_fs.session.map(|id| OptSessionId(id.raw())),
        window: source_fs.window.map(|id| OptWindowId(id.raw())),
        pane: source_fs.pane.map(|id| OptPaneId(id.raw())),
    };
    let applied = match target {
        CustomizeEditorTarget::Option {
            name,
            array_key,
            scope,
            ..
        } => {
            let is_hook = multiplexer_options::search_builtin(&name)
                .is_some_and(|row| OPTION_TABLE[row.index()].flags.is_hook());
            customize_set_option_with_shells(
                stores,
                opt_target,
                &name,
                array_key.as_deref(),
                scope,
                is_hook,
                value,
                Some(valid_shells),
                CustomizeErrorMode::Silent,
                step,
            )
        }
        CustomizeEditorTarget::KeyCommand { table, key, .. } => customize_set_key_command(
            stores,
            client,
            &table,
            key,
            value,
            CustomizeErrorMode::Silent,
            step,
        ),
        CustomizeEditorTarget::KeyNote { table, key, .. } => {
            customize_set_key_note(stores, &table, key, value, step);
            let ok = step.error.is_none();
            step.error = None;
            ok
        }
        CustomizeEditorTarget::Environment { name, scope, .. } => {
            customize_set_env(stores, source_fs.session, &name, scope, Some(value), step);
            let ok = step.error.is_none();
            step.error = None;
            ok
        }
    };
    if applied && let Err(err) = rebuild_pane_tree(stores, chooser_pane) {
        apply_rebuild_error(err, chooser_pane, step);
    }
}

pub(crate) fn apply_customize_prompt_shell_result(
    stores: &mut Stores,
    pending: &PendingCustomizeShellCheck,
    valid_shells: &[Vec<u8>],
) -> KeyStepResult {
    let mut step = KeyStepResult::default();
    let applied = customize_set_option_with_shells(
        stores,
        pending.opt_target,
        b"default-shell",
        None,
        pending.scope,
        false,
        &pending.value,
        Some(valid_shells),
        CustomizeErrorMode::Report,
        &mut step,
    );
    if let Some(msg) = step.error.take() {
        step.client_error_message = Some((pending.client, msg));
    }
    if applied
        && stores.modes.pane_top_mode(pending.chooser_pane) == Some(PaneModeKind::Customize)
        && let Err(err) = rebuild_pane_tree(stores, pending.chooser_pane)
    {
        apply_rebuild_error(err, pending.chooser_pane, &mut step);
    }
    step
}

pub(crate) fn apply_chooser_editor_result(
    stores: &mut Stores,
    client: Option<ClientId>,
    chooser_pane: PaneId,
    kind: EditorKind,
    contents: &[u8],
    valid_shells: &[Vec<u8>],
) -> KeyStepResult {
    let mut step = KeyStepResult::default();
    if contents.is_empty() {
        return step;
    }
    match kind {
        EditorKind::Buffer { name, order } => {
            apply_buffer_editor_result(stores, chooser_pane, &name, order, contents, &mut step);
        }
        EditorKind::Customize { target, source_fs } => {
            apply_customize_editor_result(
                stores,
                client,
                chooser_pane,
                target,
                source_fs,
                contents,
                valid_shells,
                &mut step,
            );
        }
    }
    if let Some(cid) = client {
        step.push_request(RequestKind::RedrawClient {
            client: cid,
            scope: RedrawScope::All,
        });
    }
    step
}
