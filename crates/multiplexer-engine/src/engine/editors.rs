use std::mem;

use multiplexer_layout::{
    FloatingBorder, FloatingPaneSpec, FocusPolicy, ModalPolicy, OverZoomPolicy, PositionSpec,
    SizeSpec, ZoomPolicy,
};
use multiplexer_options::{
    Node as OptNode, OptionValue, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
};
use multiplexer_state::{
    NewFloatingPaneSpec, PaneId, SessionId,
    environment::{self, SessionKey, Visibility},
};

use crate::{
    clients,
    commands::option_commands::{FALLBACK_SHELL, checkshell_local, spawn_shell_needs_check},
    context::ExpectedCompletion,
    hooks,
    io::{
        ACTIVE_EDITORS_MAX, CompletionOutcome, Difference, EDITOR_FILE_BYTES_MAX, ExecutableCheck,
        OUTPUT_REQUEST_LIMIT_MESSAGE, Output, PaneExitStatus, PaneStartMode, RedrawScope, Request,
        RequestId, RequestKind, TEMP_FILE_PATH_BYTES_MAX,
    },
    modes::{
        EditorKind, PendingCustomizeShellCheck, PendingEditorStart, apply_chooser_editor_result,
        apply_customize_prompt_shell_result,
    },
    upstream::TMUX_VERSION,
};

use super::settle::push_error_reply;
use super::{ActiveCustomizeShellCheck, ActiveEditor, AsyncEvalTarget, EditorPhase, Engine};

impl Engine {
    pub(super) fn flush_pending_editors(&mut self, _now_ms: u64, output: &mut Output) {
        for pane in self.stores.modes.drain_cancelled_editor_panes() {
            for editor in &mut self.active_editors {
                if editor.chooser_pane == pane {
                    editor.cancelled = true;
                }
            }
        }
        for pending in self.stores.modes.drain_pending_editor_starts() {
            self.launch_pending_editor(pending, output);
        }
    }

    fn launch_pending_editor(&mut self, pending: PendingEditorStart, output: &mut Output) {
        let Some(req_id) = self.try_emit_waited_request(
            RequestKind::CreateTempFile {
                contents: pending.contents,
            },
            output,
        ) else {
            self.stores.modes.clear_pane_editing(pending.chooser_pane);
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        self.active_editors.push(ActiveEditor {
            client: pending.client,
            chooser_pane: pending.chooser_pane,
            session: pending.session,
            window: pending.window,
            kind: pending.kind,
            cancelled: false,
            phase: EditorPhase::CreatingTempFile { request: req_id },
        });
    }

    pub(super) fn launch_customize_shell_check(
        &mut self,
        pending: PendingCustomizeShellCheck,
        output: &mut Output,
    ) {
        if self
            .active_editors
            .len()
            .saturating_add(self.pending_customize_shells.len())
            >= ACTIVE_EDITORS_MAX
        {
            push_error_reply(
                output,
                None,
                format!("too many active editors (max {ACTIVE_EDITORS_MAX})").into_bytes(),
            );
            return;
        }
        let path = clients::c_string_prefix(&pending.value).to_vec();
        let Some(req_id) =
            self.try_emit_waited_request(RequestKind::CheckExecutable { path }, output)
        else {
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        self.pending_customize_shells
            .push(ActiveCustomizeShellCheck {
                request: req_id,
                pending,
            });
    }

    pub(super) fn complete_customize_shell_check(
        &mut self,
        now_ms: u64,
        pos: usize,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        if !ExpectedCompletion::CheckExecutable.matches(outcome) {
            push_error_reply(
                output,
                None,
                b"completion does not match waiting request".to_vec(),
            );
            return;
        }
        let active = self.pending_customize_shells.remove(pos);
        let valid_shells = match Self::decode_executable_checked(outcome) {
            Ok(ExecutableCheck::Executable) => vec![active.pending.value.clone()],
            Ok(ExecutableCheck::NotExecutable) | Err(_) => Vec::new(),
        };
        let mut step =
            apply_customize_prompt_shell_result(&mut self.stores, &active.pending, &valid_shells);
        self.emit_key_step_requests(&mut step, output);
        if let Some((cid, msg)) = step.client_error_message.take()
            && self.client_is_alive(Some(cid))
        {
            clients::emit_attached_terminal_error(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                now_ms,
                cid,
                &msg,
            );
        }
        if let Some((pane, queries)) = step.needed_rebuild_facts.take() {
            self.start_async_fact_eval(
                AsyncEvalTarget::ChooserRebuild(pane),
                queries,
                true,
                output,
            );
        }
        self.emit_redraw_for_pane(active.pending.chooser_pane, output);
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        self.drain_if_ready(now_ms, output);
    }

    fn decode_executable_checked<'a>(
        outcome: &CompletionOutcome<'a>,
    ) -> Result<ExecutableCheck, &'a [u8]> {
        match *outcome {
            CompletionOutcome::ExecutableChecked { executable } => Ok(executable),
            CompletionOutcome::Failed { reason } => Err(reason),
            CompletionOutcome::Started { .. }
            | CompletionOutcome::JobFinished { .. }
            | CompletionOutcome::FileRead { .. }
            | CompletionOutcome::FileWritten
            | CompletionOutcome::GlobMatched { .. }
            | CompletionOutcome::CopyModeDone { .. }
            | CompletionOutcome::PaneCaptured { .. }
            | CompletionOutcome::PaneHistoryCleared
            | CompletionOutcome::PaneHistoryTrimmed
            | CompletionOutcome::PipeOpened { .. }
            | CompletionOutcome::PaneInputFinished
            | CompletionOutcome::PaneFacts { .. }
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. } => {
                unreachable!("CheckExecutable completion kind checked above");
            }
        }
    }

    pub(super) fn find_active_editor_by_request(&self, request: RequestId) -> Option<usize> {
        self.active_editors.iter().position(|ed| match ed.phase {
            EditorPhase::CreatingTempFile { request: id }
            | EditorPhase::CheckingShell { request: id, .. }
            | EditorPhase::StartingPane { request: id, .. }
            | EditorPhase::ReadingFile { request: id, .. }
            | EditorPhase::CheckingOptionShell { request: id, .. } => id == request,
            EditorPhase::Running { .. } => false,
        })
    }

    fn emit_remove_file(&mut self, path: Vec<u8>, output: &mut Output) {
        let req_id = self.allocate_request_id();
        output.push_request(Request {
            id: req_id,
            kind: RequestKind::RemoveFile { path },
        });
    }

    pub(super) fn complete_active_editor(
        &mut self,
        now_ms: u64,
        pos: usize,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let Some(expected) = self.active_editors[pos].phase.expected_completion() else {
            return;
        };
        if !expected.matches(outcome) {
            push_error_reply(
                output,
                None,
                b"completion does not match waiting request".to_vec(),
            );
            return;
        }
        let mut editor = self.active_editors.remove(pos);
        let phase = mem::replace(
            &mut editor.phase,
            EditorPhase::CreatingTempFile {
                request: RequestId(0),
            },
        );
        match phase {
            EditorPhase::CreatingTempFile { .. } => {
                self.complete_editor_temp_file(editor, outcome, output);
            }
            EditorPhase::CheckingShell {
                path, candidate, ..
            } => {
                self.complete_editor_shell_check(editor, path, candidate, outcome, output);
            }
            EditorPhase::StartingPane {
                editor_pane,
                spec,
                path,
                command,
                shell,
                ..
            } => {
                self.complete_editor_pane_start(
                    now_ms,
                    editor,
                    editor_pane,
                    spec,
                    path,
                    command,
                    shell,
                    outcome,
                    output,
                );
            }
            EditorPhase::ReadingFile { path, .. } => {
                self.complete_editor_file_read(editor, path, outcome, output);
            }
            EditorPhase::CheckingOptionShell {
                contents,
                candidate,
                ..
            } => {
                self.complete_editor_option_shell_check(
                    editor, &contents, candidate, outcome, output,
                );
            }
            EditorPhase::Running { .. } => {}
        }
        self.drain_if_ready(now_ms, output);
    }

    fn decode_editor_temp_file_path(outcome: &CompletionOutcome<'_>) -> Result<Vec<u8>, Vec<u8>> {
        let path = match outcome {
            CompletionOutcome::TempFileCreated { path } => *path,
            CompletionOutcome::Failed { reason } => return Err(reason.to_vec()),
            CompletionOutcome::Started { .. }
            | CompletionOutcome::JobFinished { .. }
            | CompletionOutcome::FileRead { .. }
            | CompletionOutcome::FileWritten
            | CompletionOutcome::GlobMatched { .. }
            | CompletionOutcome::CopyModeDone { .. }
            | CompletionOutcome::PaneCaptured { .. }
            | CompletionOutcome::PaneHistoryCleared
            | CompletionOutcome::PaneHistoryTrimmed
            | CompletionOutcome::PipeOpened { .. }
            | CompletionOutcome::PaneInputFinished
            | CompletionOutcome::PaneFacts { .. }
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                unreachable!("CreateTempFile completion kind checked above");
            }
        };
        if path.len() > TEMP_FILE_PATH_BYTES_MAX {
            return Err(
                format!("temp file path too long (max {TEMP_FILE_PATH_BYTES_MAX} bytes)")
                    .into_bytes(),
            );
        }
        if path.is_empty() {
            return Err(b"empty temp file path".to_vec());
        }
        Ok(path.to_vec())
    }

    fn complete_editor_temp_file(
        &mut self,
        editor: ActiveEditor,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let path_vec = match Self::decode_editor_temp_file_path(outcome) {
            Ok(path) => path,
            Err(message) => {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                push_error_reply(output, None, message);
                return;
            }
        };
        if editor.cancelled {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            self.emit_remove_file(path_vec, output);
            return;
        }
        let raw_shell = self
            .stores
            .options
            .get(
                OptNode::Session(OptSessionId(editor.session.raw())),
                b"default-shell",
            )
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) => Some(text.as_slice()),
                _ => None,
            })
            .unwrap_or(FALLBACK_SHELL);
        if let Some(candidate) = spawn_shell_needs_check(self.stores.paths, raw_shell) {
            let Some(req_id) = self.try_emit_waited_request(
                RequestKind::CheckExecutable {
                    path: candidate.clone(),
                },
                output,
            ) else {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                self.emit_remove_file(path_vec, output);
                push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
                return;
            };
            self.active_editors.push(ActiveEditor {
                phase: EditorPhase::CheckingShell {
                    request: req_id,
                    path: path_vec,
                    candidate,
                },
                ..editor
            });
            return;
        }
        self.start_editor_pane(editor, path_vec, FALLBACK_SHELL.to_vec(), output);
    }

    fn complete_editor_shell_check(
        &mut self,
        editor: ActiveEditor,
        path: Vec<u8>,
        candidate: Vec<u8>,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let shell = match Self::decode_executable_checked(outcome) {
            Ok(ExecutableCheck::Executable) => candidate,
            Ok(ExecutableCheck::NotExecutable) => FALLBACK_SHELL.to_vec(),
            Err(reason) => {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                self.emit_remove_file(path, output);
                push_error_reply(output, None, reason.to_vec());
                return;
            }
        };
        self.start_editor_pane(editor, path, shell, output);
    }

    fn build_editor_floating_spec(width: u32, height: u32) -> FloatingPaneSpec {
        let sx = (width.saturating_mul(9) / 10).max(1);
        let sy = (height.saturating_mul(9) / 10).max(1);
        let x = width / 2 - sx / 2;
        let y = height / 2 - sy / 2;
        FloatingPaneSpec {
            width: Some(SizeSpec::Cells(sx)),
            height: Some(SizeSpec::Cells(sy)),
            x: Some(PositionSpec::Cells(i32::try_from(x).unwrap_or(0))),
            y: Some(PositionSpec::Cells(i32::try_from(y).unwrap_or(0))),
            border: FloatingBorder::Bordered,
            modal: ModalPolicy::Modal,
            over_zoom: OverZoomPolicy::FloatOverZoom,
            focus: FocusPolicy::Attach,
            zoom: ZoomPolicy::Unzoom,
        }
    }

    fn build_editor_command(&self, path: &[u8]) -> Vec<u8> {
        let editor_bin = self
            .stores
            .options
            .get(OptNode::Server, b"editor")
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) => Some(text.as_slice()),
                _ => None,
            })
            .unwrap_or(b"");
        let mut cmd = Vec::with_capacity(editor_bin.len() + 1 + path.len());
        cmd.extend_from_slice(editor_bin);
        cmd.push(b' ');
        cmd.extend_from_slice(path);
        cmd
    }

    fn abort_editor_before_start(
        &mut self,
        chooser_pane: PaneId,
        path: Vec<u8>,
        message: Vec<u8>,
        output: &mut Output,
    ) {
        self.stores.modes.clear_pane_editing(chooser_pane);
        self.emit_remove_file(path, output);
        push_error_reply(output, None, message);
    }

    fn prepare_editor_pane_rect(
        &self,
        editor: &ActiveEditor,
    ) -> Option<(FloatingPaneSpec, multiplexer_layout::SignedRect)> {
        if editor.cancelled
            || self.stores.state.session(editor.session).is_none()
            || self.stores.state.window_modal_pane(editor.window).is_some()
        {
            return None;
        }
        let win = self.stores.state.window(editor.window)?;
        let spec = Self::build_editor_floating_spec(win.width, win.height);
        let target_pane = if self.stores.state.pane(editor.chooser_pane).is_some() {
            editor.chooser_pane
        } else {
            win.active_pane
        };
        let rect = self
            .stores
            .state
            .preview_new_floating_pane(editor.window, target_pane, spec)
            .ok()?;
        Some((spec, rect))
    }

    fn start_editor_pane(
        &mut self,
        editor: ActiveEditor,
        path: Vec<u8>,
        shell: Vec<u8>,
        output: &mut Output,
    ) {
        let Some((spec, rect)) = self.prepare_editor_pane_rect(&editor) else {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            self.emit_remove_file(path, output);
            return;
        };
        if output.remaining_request_capacity() == 0 {
            output.record_dropped_requests(1);
            self.abort_editor_before_start(
                editor.chooser_pane,
                path,
                OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
                output,
            );
            return;
        }
        let Ok(editor_pane) = self.stores.state.allocate_pane_id() else {
            self.abort_editor_before_start(
                editor.chooser_pane,
                path,
                b"pane ids exhausted".to_vec(),
                output,
            );
            return;
        };
        let cmd = self.build_editor_command(&path);
        let environment = self.build_editor_pane_env(editor.session, editor_pane, &shell);
        let kind = RequestKind::StartPane {
            pane: editor_pane,
            arguments: vec![cmd.clone()],
            shell: shell.clone(),
            mode: PaneStartMode::ShellCommand,
            directory: Some(b"/tmp".to_vec()),
            environment,
            width: rect.width,
            height: rect.height,
        };
        let Some(req_id) = self.try_emit_waited_request(kind, output) else {
            self.abort_editor_before_start(
                editor.chooser_pane,
                path,
                OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec(),
                output,
            );
            return;
        };
        self.active_editors.push(ActiveEditor {
            phase: EditorPhase::StartingPane {
                request: req_id,
                editor_pane,
                spec,
                path,
                command: cmd,
                shell,
            },
            ..editor
        });
    }

    fn build_editor_pane_env(
        &self,
        session: SessionId,
        pane_id: PaneId,
        shell: &[u8],
    ) -> Vec<(Vec<u8>, Vec<u8>)> {
        let limits = self.stores.environment.limits();
        let Ok(mut child) = environment::Environment::try_new(limits) else {
            return Vec::new();
        };
        let _ = child.copy_from(self.stores.environment.global()).ok();
        if let Some(senv) = self
            .stores
            .environment
            .session(SessionKey::new(session.raw()))
        {
            let _ = child.copy_from(senv).ok();
        }
        let default_term = self
            .stores
            .options
            .get(OptNode::Server, b"default-terminal")
            .and_then(|(_, entry)| match &entry.value {
                OptionValue::Scalar(ScalarValue::String(text)) if !text.is_empty() => {
                    Some(text.as_slice())
                }
                _ => None,
            })
            .unwrap_or(b"tmux-256color");
        let _ = child.set(b"TERM", default_term, Visibility::Visible).ok();
        let _ = child
            .set(b"TERM_PROGRAM", b"tmux", Visibility::Visible)
            .ok();
        let _ = child
            .set(
                b"TERM_PROGRAM_VERSION",
                TMUX_VERSION.as_bytes(),
                Visibility::Visible,
            )
            .ok();
        let _ = child
            .set(b"COLORTERM", b"truecolor", Visibility::Visible)
            .ok();
        let pane_var = format!("%{}", pane_id.raw());
        let _ = child
            .set(b"TMUX_PANE", pane_var.as_bytes(), Visibility::Visible)
            .ok();
        if child.find(b"PATH").is_none() {
            let _ = child
                .set(b"PATH", b"/usr/bin:/bin", Visibility::Visible)
                .ok();
        }
        let _ = child.set(b"SHELL", shell, Visibility::Visible).ok();
        child
            .process_entries()
            .map(|(k, v)| (k.to_vec(), v.to_vec()))
            .collect()
    }

    fn decode_editor_start_pid(outcome: &CompletionOutcome<'_>) -> Result<u32, Vec<u8>> {
        match *outcome {
            CompletionOutcome::Started { pid } => Ok(pid),
            CompletionOutcome::Failed { reason } => Err(reason.to_vec()),
            CompletionOutcome::JobFinished { .. }
            | CompletionOutcome::FileRead { .. }
            | CompletionOutcome::FileWritten
            | CompletionOutcome::GlobMatched { .. }
            | CompletionOutcome::CopyModeDone { .. }
            | CompletionOutcome::PaneCaptured { .. }
            | CompletionOutcome::PaneHistoryCleared
            | CompletionOutcome::PaneHistoryTrimmed
            | CompletionOutcome::PipeOpened { .. }
            | CompletionOutcome::PaneInputFinished
            | CompletionOutcome::PaneFacts { .. }
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                unreachable!("StartPane completion kind checked above");
            }
        }
    }

    fn abort_editor_pane_start(
        &mut self,
        chooser_pane: PaneId,
        editor_pane: PaneId,
        path: Vec<u8>,
        output: &mut Output,
    ) {
        self.stores.modes.clear_pane_editing(chooser_pane);
        self.emit_remove_file(path, output);
        let req_id = self.allocate_request_id();
        output.push_request(Request {
            id: req_id,
            kind: RequestKind::ClosePane { pane: editor_pane },
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits floating modal editor pane after host StartPane completes"
    )]
    fn complete_editor_pane_start(
        &mut self,
        now_ms: u64,
        editor: ActiveEditor,
        editor_pane: PaneId,
        spec: FloatingPaneSpec,
        path: Vec<u8>,
        command: Vec<u8>,
        shell: Vec<u8>,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let pid = match Self::decode_editor_start_pid(outcome) {
            Ok(pid) => pid,
            Err(message) => {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                self.emit_remove_file(path, output);
                push_error_reply(output, None, message);
                return;
            }
        };
        let target_pane = self.stores.state.window(editor.window).map(|w| {
            if self.stores.state.pane(editor.chooser_pane).is_some() {
                editor.chooser_pane
            } else {
                w.active_pane
            }
        });
        let Some(target_pane) = target_pane else {
            self.abort_editor_pane_start(editor.chooser_pane, editor_pane, path, output);
            return;
        };
        if self
            .stores
            .state
            .commit_new_floating_pane(NewFloatingPaneSpec {
                window: editor.window,
                target_pane,
                new_pane: editor_pane,
                pid,
                spec,
                over_zoom: true,
                borderless: false,
            })
            .is_err()
        {
            self.abort_editor_pane_start(editor.chooser_pane, editor_pane, path, output);
            return;
        }
        self.stores.reconcile_events_phase1(now_ms);
        self.stores.reconcile_events_phase3();
        self.configure_started_editor_pane(editor.chooser_pane, editor_pane, pid, command, shell);
        if let Some(cid) = editor.client
            && self.client_is_alive(Some(cid))
        {
            let req_id = self.allocate_request_id();
            output.push_request(Request {
                id: req_id,
                kind: RequestKind::RedrawClient {
                    client: cid,
                    scope: RedrawScope::All,
                },
            });
        }
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
        self.active_editors.push(ActiveEditor {
            phase: EditorPhase::Running { editor_pane, path },
            ..editor
        });
    }

    fn configure_started_editor_pane(
        &mut self,
        chooser_pane: PaneId,
        editor_pane: PaneId,
        pid: u32,
        command: Vec<u8>,
        shell: Vec<u8>,
    ) {
        let _ = self
            .stores
            .options
            .set_builtin_scalar(
                OptNode::Pane(OptPaneId(editor_pane.raw())),
                b"remain-on-exit",
                ScalarValue::Choice(0),
            )
            .ok();
        self.stores.modes.set_pane_editor_pid(chooser_pane, pid);
        if let Some(meta) = self.stores.pane_meta_mut(editor_pane) {
            meta.start_command = vec![command];
            meta.start_path = b"/tmp".to_vec();
            meta.shell = shell;
        }
    }

    pub(super) fn on_editor_pane_exited(
        &mut self,
        pos: usize,
        status: PaneExitStatus,
        output: &mut Output,
    ) {
        let editor = self.active_editors.remove(pos);
        let EditorPhase::Running { path, .. } = editor.phase else {
            return;
        };
        let ok_exit = matches!(status, PaneExitStatus::Exited(0)) && !editor.cancelled;
        if !ok_exit {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            self.emit_remove_file(path, output);
            return;
        }
        let Some(req_id) =
            self.try_emit_waited_request(RequestKind::ReadFile { path: path.clone() }, output)
        else {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            self.emit_remove_file(path, output);
            push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
            return;
        };
        self.active_editors.push(ActiveEditor {
            phase: EditorPhase::ReadingFile {
                request: req_id,
                path,
            },
            ..editor
        });
    }

    fn editor_default_shell_candidate<'a>(
        &self,
        editor: &ActiveEditor,
        contents: &'a [u8],
    ) -> Option<&'a [u8]> {
        let EditorKind::Customize {
            target:
                multiplexer_modes::tree::CustomizeEditorTarget::Option {
                    ref name,
                    array_key: None,
                    ..
                },
            ..
        } = editor.kind
        else {
            return None;
        };
        if name != b"default-shell" {
            return None;
        }
        let trimmed = contents.strip_suffix(b"\n").unwrap_or(contents);
        let value = clients::c_string_prefix(trimmed);
        checkshell_local(self.stores.paths, value).then_some(value)
    }

    fn decode_editor_file_read<'a>(
        outcome: &CompletionOutcome<'a>,
    ) -> Result<Option<&'a [u8]>, Vec<u8>> {
        match *outcome {
            CompletionOutcome::FileRead { contents } => {
                if contents.len() > EDITOR_FILE_BYTES_MAX {
                    return Err(format!(
                        "editor file too large (max {EDITOR_FILE_BYTES_MAX} bytes)"
                    )
                    .into_bytes());
                }
                Ok(Some(contents))
            }
            CompletionOutcome::Failed { .. } => Ok(None),
            CompletionOutcome::Started { .. }
            | CompletionOutcome::JobFinished { .. }
            | CompletionOutcome::FileWritten
            | CompletionOutcome::GlobMatched { .. }
            | CompletionOutcome::CopyModeDone { .. }
            | CompletionOutcome::PaneCaptured { .. }
            | CompletionOutcome::PaneHistoryCleared
            | CompletionOutcome::PaneHistoryTrimmed
            | CompletionOutcome::PipeOpened { .. }
            | CompletionOutcome::PaneInputFinished
            | CompletionOutcome::PaneFacts { .. }
            | CompletionOutcome::PopupOpened
            | CompletionOutcome::TempFileCreated { .. }
            | CompletionOutcome::AccountResolved { .. }
            | CompletionOutcome::AccountNamesResolved { .. }
            | CompletionOutcome::TerminalsReport { .. }
            | CompletionOutcome::JobsReport { .. }
            | CompletionOutcome::ExecutableChecked { .. } => {
                unreachable!("ReadFile completion kind checked above");
            }
        }
    }

    fn complete_editor_file_read(
        &mut self,
        editor: ActiveEditor,
        path: Vec<u8>,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        self.emit_remove_file(path, output);
        let contents = match Self::decode_editor_file_read(outcome) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                return;
            }
            Err(message) => {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                push_error_reply(output, None, message);
                return;
            }
        };
        if editor.cancelled {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            return;
        }
        if let Some(value) = self.editor_default_shell_candidate(&editor, contents) {
            let kind = RequestKind::CheckExecutable {
                path: value.to_vec(),
            };
            let Some(req_id) = self.try_emit_waited_request(kind, output) else {
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                push_error_reply(output, None, OUTPUT_REQUEST_LIMIT_MESSAGE.to_vec());
                return;
            };
            self.active_editors.push(ActiveEditor {
                phase: EditorPhase::CheckingOptionShell {
                    request: req_id,
                    contents: contents.to_vec(),
                    candidate: value.to_vec(),
                },
                ..editor
            });
            return;
        }
        self.finish_editor_apply(editor, contents, &[], output);
    }

    fn complete_editor_option_shell_check(
        &mut self,
        editor: ActiveEditor,
        contents: &[u8],
        candidate: Vec<u8>,
        outcome: &CompletionOutcome<'_>,
        output: &mut Output,
    ) {
        let valid_shells = match Self::decode_executable_checked(outcome) {
            Ok(ExecutableCheck::Executable) => vec![candidate],
            Ok(ExecutableCheck::NotExecutable) | Err(_) => Vec::new(),
        };
        if editor.cancelled {
            self.stores.modes.clear_pane_editing(editor.chooser_pane);
            return;
        }
        self.finish_editor_apply(editor, contents, &valid_shells, output);
    }

    fn finish_editor_apply(
        &mut self,
        editor: ActiveEditor,
        contents: &[u8],
        valid_shells: &[Vec<u8>],
        output: &mut Output,
    ) {
        self.stores.modes.clear_pane_editing(editor.chooser_pane);
        let mut step = apply_chooser_editor_result(
            &mut self.stores,
            editor.client,
            editor.chooser_pane,
            editor.kind,
            contents,
            valid_shells,
        );
        for quirk in step.differences.drain(..) {
            output.push_difference(Difference::new(quirk));
        }
        self.emit_key_step_requests(&mut step, output);
        if let Some(err) = step.error {
            push_error_reply(output, None, err);
        }
        clients::flush_control_notifications(&mut self.stores, output, &mut self.next_request_id);
    }

    pub(super) fn cleanup_vanished_editors(&mut self, output: &mut Output) {
        let mut idx = 0;
        while idx < self.active_editors.len() {
            let vanished = matches!(
                self.active_editors[idx].phase,
                EditorPhase::Running { editor_pane, .. }
                    if self.stores.state.pane(editor_pane).is_none()
            );
            if vanished {
                let editor = self.active_editors.remove(idx);
                self.stores.modes.clear_pane_editing(editor.chooser_pane);
                if let EditorPhase::Running { path, .. } = editor.phase {
                    self.emit_remove_file(path, output);
                }
            } else {
                idx += 1;
            }
        }
        let state = &self.stores.state;
        let stores = &self.stores;
        self.pending_async_evals.retain(|entry| match entry.target {
            AsyncEvalTarget::ChooserRebuild(pane) => state.pane(pane).is_some(),
            AsyncEvalTarget::AutomaticRename(window) => state.window(window).is_some(),
            AsyncEvalTarget::HookMonitor(id) => hooks::monitor_exists(stores, id),
            AsyncEvalTarget::ControlSubscription(client) => state.client(client).is_some(),
        });
        self.prune_deferred_chooser_rebuilds();
    }
}
