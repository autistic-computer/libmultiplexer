use std::{collections::VecDeque, mem};

use multiplexer_control::CommandSource;
use multiplexer_lang::{
    Command, CommandKind, ParseContext, ParseListOutcome, parse_arguments, parse_string,
};
use multiplexer_state::{ClientId, SavedStateEvents, find::FindState};
use multiplexer_text::key::KeyCode;

use crate::{
    clients::{self, ControlGuard},
    context::{
        BackAppend, FrontInsert, InsertClient, InsertGroup, InsertedCommands, OwnedCaller,
        QueueCallback, QueueClient, QueueKey, SourceDepthOwner,
    },
    hooks::{self, QueueHookContext},
    io::{Caller, CommandId, Difference, Output, RequestId, allocate_request_id},
    modes::{KeyDelivery, MouseEventData, PromptOwner, key_meets_arrival_handler},
    table::{CommandFlags, command_row},
};

use super::settle::push_error_reply;
use super::{
    BackgroundJob, COMMAND_ARGUMENTS_MAX, COMMAND_BYTES_MAX, DeferredCallback, Engine,
    KeyEventOrigin, QueueBody, QueueItem, QueueItemBody, SettledCommand, SharedCurrent,
};

impl Engine {
    pub(super) fn submission_queue_client(&mut self, client: Option<ClientId>) -> QueueClient {
        match client {
            Some(id) => QueueClient::Connected(id),
            None if self.stores.cfg_finished() => {
                let caller = self.next_cli_caller;
                self.next_cli_caller = caller.wrapping_add(1);
                QueueClient::Cli(caller)
            }
            None => QueueClient::None,
        }
    }

    pub(super) fn total_queued(&self) -> usize {
        self.queues
            .total_len()
            .saturating_add(self.deferred_callbacks.len())
    }

    pub(super) fn client_is_alive(&self, client: Option<ClientId>) -> bool {
        client.is_none_or(|cid| self.stores.state.client(cid).is_some())
    }

    pub(super) fn close_dropped_control_guards(
        &mut self,
        guards: &mut Vec<ControlGuard>,
        output: &mut Output,
    ) {
        if guards.is_empty() {
            return;
        }
        crate::small_sort::sort_stable_by(guards, |a, b| {
            a.client
                .cmp(&b.client)
                .then_with(|| b.time.cmp(&a.time))
                .then_with(|| b.number.cmp(&a.number))
        });
        for guard in guards.drain(..) {
            self.close_dropped_control_guard(Some(guard), output);
        }
    }

    pub(super) fn close_dropped_control_guard(
        &mut self,
        guard: Option<ControlGuard>,
        output: &mut Output,
    ) {
        let Some(active) = guard else {
            return;
        };
        let has_reader = self.stores.client_store.get(active.client).is_some()
            || self.stores.client_store.has_exiting_client(active.client);
        if has_reader {
            clients::finish_control_guard(
                &mut self.stores,
                output,
                &mut self.next_request_id,
                Some(active),
                true,
            );
        }
    }

    fn drop_deferred_callbacks(
        callbacks: &mut VecDeque<DeferredCallback>,
        mut should_drop: impl FnMut(&DeferredCallback) -> bool,
        dropped_guards: &mut Vec<ControlGuard>,
    ) {
        callbacks.retain(|cb| {
            let dropped = should_drop(cb);
            if dropped && let Some(guard) = cb.frame.guard {
                dropped_guards.push(guard);
            }
            !dropped
        });
    }

    pub(super) fn release_unapplied_front_inserts(&mut self, queue_front: &[FrontInsert]) {
        for entry in queue_front {
            if let FrontInsert::Callback {
                source_depth: Some(owner),
                ..
            } = entry
            {
                self.stores.decrement_source_depth(owner.0);
            }
        }
    }

    pub(super) fn release_dropped_source_depths(&mut self, owners: &[SourceDepthOwner]) {
        for &owner in owners {
            self.stores.decrement_source_depth(owner.0);
        }
    }

    pub(super) fn purge_dead_client(&mut self, client: ClientId, output: &mut Output) {
        let removed = self.queues.remove_client(client);
        self.release_dropped_source_depths(&removed.dropped_source_depths);
        if !removed.dropped_source_depths.is_empty() && self.stores.cfg_finished() {
            drop(self.stores.drain_cfg_causes());
        }
        if let Some(installed) = removed.dropped_popup {
            self.cleanup_dropped_wait_popup(installed, output);
        }
        let mut dropped_guards = Vec::new();
        if let Some(guard) = removed.dropped_guard {
            dropped_guards.push(guard);
        }
        if let Some(mut waiting) = removed.waiting_facts {
            if let Some(deferred) = waiting.frame.deferred_effects.take() {
                self.release_unapplied_front_inserts(&deferred.queue_front);
            }
            if let Some(guard) = waiting.frame.guard.take() {
                dropped_guards.push(guard);
            }
            let has_state = !waiting.frame.deferred_state_events.is_empty();
            if has_state {
                let saved = mem::take(&mut waiting.frame.deferred_state_events);
                self.stores.state.prepend_event_snapshot(saved);
            }
            let has_buffers = !waiting.frame.deferred_buffer_events.is_empty();
            if has_buffers {
                let saved = mem::take(&mut waiting.frame.deferred_buffer_events);
                self.stores.prepend_buffer_events(saved);
            }
            if has_state || has_buffers {
                clients::flush_control_notifications(
                    &mut self.stores,
                    output,
                    &mut self.next_request_id,
                );
            }
            if has_state {
                self.stores.reconcile_events_phase3();
            }
        }
        if let Some(job) = removed.delayed_job {
            self.delayed_jobs.push(job);
        }
        if let Some(waiting) = removed.background_job {
            self.background_jobs.push(BackgroundJob {
                frame: waiting.frame,
                request: waiting.request,
                expected: waiting.expected,
                on_complete: waiting.on_complete,
            });
        }
        hooks::cancel_client_waits(&mut self.stores.hooks, client);
        Self::drop_deferred_callbacks(
            &mut self.deferred_callbacks,
            |cb| cb.client == Some(client) || cb.frame.client == Some(client),
            &mut dropped_guards,
        );
        self.close_dropped_control_guards(&mut dropped_guards, output);
    }

    pub(super) fn purge_dead_clients(&mut self, output: &mut Output) {
        let mut idx = 0usize;
        while idx < self.queues.clients.len() {
            let cid = self.queues.clients[idx].0;
            if self.stores.state.client(cid).is_none() {
                self.purge_dead_client(cid, output);
            } else {
                idx += 1;
            }
        }
        let mut dropped_guards = Vec::new();
        let state = &self.stores.state;
        Self::drop_deferred_callbacks(
            &mut self.deferred_callbacks,
            |cb| {
                cb.client.is_some_and(|cid| state.client(cid).is_none())
                    || cb
                        .frame
                        .client
                        .is_some_and(|cid| state.client(cid).is_none())
            },
            &mut dropped_guards,
        );
        self.close_dropped_control_guards(&mut dropped_guards, output);
        let stale_prompts = self.queues.take_prompts_matching(|wp| match wp.owner {
            PromptOwner::Client(cid) => self.stores.state.client(cid).is_none(),
            PromptOwner::Pane(pid) => self.stores.state.pane(pid).is_none(),
        });
        let _ = stale_prompts;
    }

    pub(super) fn submit_command_argv(
        &mut self,
        now_ms: u64,
        client: Option<ClientId>,
        caller: Caller<'_>,
        arguments: &[&[u8]],
        output: &mut Output,
    ) {
        let Some(first_id) = self.allocate_command_id() else {
            push_error_reply(output, None, b"command ids exhausted".to_vec());
            return;
        };
        if let Err(message) = check_command_size(arguments) {
            push_error_reply(output, Some(first_id), message);
            return;
        }
        let owned_caller = match OwnedCaller::from_caller(caller) {
            Ok(owned) => owned,
            Err(message) => {
                push_error_reply(output, Some(first_id), message);
                return;
            }
        };
        let aliases = self.stores.command_aliases();
        let parse_ctx = ParseContext {
            home: owned_caller.home.as_deref(),
            user_homes: &[],
            aliases: &aliases,
            expand: None,
        };
        if client.is_none() {
            self.cli_raw_buffer_source = None;
            self.cli_client_exited = true;
        }
        let outcome = parse_arguments(&parse_ctx, &mut self.stores.parse_env, arguments);
        self.enqueue_parse_outcome(
            now_ms,
            first_id,
            client,
            CommandSource::Other,
            &owned_caller,
            outcome,
            output,
        );
    }

    pub(super) fn submit_command_text(
        &mut self,
        now_ms: u64,
        client: Option<ClientId>,
        caller: Caller<'_>,
        text: &[u8],
        output: &mut Output,
    ) {
        let Some(first_id) = self.allocate_command_id() else {
            push_error_reply(output, None, b"command ids exhausted".to_vec());
            return;
        };
        if text.len() > COMMAND_BYTES_MAX {
            push_error_reply(
                output,
                Some(first_id),
                format!("command too large (max {COMMAND_BYTES_MAX} bytes)").into_bytes(),
            );
            return;
        }
        let owned_caller = match OwnedCaller::from_caller(caller) {
            Ok(owned) => owned,
            Err(message) => {
                push_error_reply(output, Some(first_id), message);
                return;
            }
        };
        let aliases = self.stores.command_aliases();
        let parse_ctx = ParseContext {
            home: owned_caller.home.as_deref(),
            user_homes: &[],
            aliases: &aliases,
            expand: None,
        };
        if client.is_none() {
            self.cli_raw_buffer_source = None;
            self.cli_client_exited = true;
        }
        let before_env = self.stores.parse_env.clone();
        let outcome = parse_string(&parse_ctx, &mut self.stores.parse_env, text);
        crate::commands::queue_commands::sync_parse_env_to_global(
            &before_env,
            &self.stores.parse_env,
            &mut self.stores.environment,
        );
        let source = if client.is_some() {
            CommandSource::Control
        } else {
            CommandSource::Other
        };
        self.enqueue_parse_outcome(
            now_ms,
            first_id,
            client,
            source,
            &owned_caller,
            outcome,
            output,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper passing submission fields"
    )]
    fn enqueue_parse_outcome(
        &mut self,
        now_ms: u64,
        first_id: CommandId,
        client: Option<ClientId>,
        source: CommandSource,
        caller: &OwnedCaller,
        outcome: ParseListOutcome,
        output: &mut Output,
    ) {
        for fix in outcome.fixes.iter() {
            output.push_difference(Difference::new(fix.quirk_id()));
        }
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        match outcome.result {
            Err(diagnostic) => {
                self.enqueue_parse_error(
                    now_ms,
                    first_id,
                    client,
                    source,
                    diagnostic.message,
                    queue_limit,
                    output,
                );
            }
            Ok(commands) if commands.is_empty() => {
                self.enqueue_empty_command(now_ms, first_id, client, source, queue_limit, output);
            }
            Ok(commands) => {
                if clients::is_readonly_terminal_client(&self.stores, client)
                    && commands
                        .iter()
                        .any(|cmd| !command_row(cmd.kind).flags.contains(CommandFlags::READONLY))
                {
                    let qc = self.submission_queue_client(client);
                    self.deliver_command_error(
                        now_ms,
                        Some(first_id),
                        qc,
                        qc,
                        false,
                        b"client is read-only".to_vec(),
                        output,
                    );
                    return;
                }
                self.enqueue_parsed_commands(
                    now_ms,
                    first_id,
                    client,
                    source,
                    caller,
                    commands,
                    queue_limit,
                    output,
                );
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "queues a parse error item onto the submitting client's queue"
    )]
    fn enqueue_parse_error(
        &mut self,
        now_ms: u64,
        first_id: CommandId,
        client: Option<ClientId>,
        source: CommandSource,
        message: Vec<u8>,
        queue_limit: usize,
        output: &mut Output,
    ) {
        if self.total_queued() >= queue_limit {
            push_error_reply(output, Some(first_id), b"command queue full".to_vec());
            return;
        }
        let queue_client = self.submission_queue_client(client);
        self.queues.push_back(
            queue_client.queue_key(),
            QueueItem {
                id: Some(first_id),
                group: 0,
                queue_client,
                source,
                body: QueueItemBody::Boxed(Box::new(QueueBody::ParseError { message })),
            },
        );
        self.drain_if_ready(now_ms, output);
    }

    fn enqueue_empty_command(
        &mut self,
        now_ms: u64,
        first_id: CommandId,
        client: Option<ClientId>,
        source: CommandSource,
        queue_limit: usize,
        output: &mut Output,
    ) {
        if self.total_queued() >= queue_limit {
            push_error_reply(output, Some(first_id), b"command queue full".to_vec());
            return;
        }
        let queue_client = self.submission_queue_client(client);
        self.queues.push_back(
            queue_client.queue_key(),
            QueueItem {
                id: Some(first_id),
                group: 0,
                queue_client,
                source,
                body: QueueItemBody::Empty,
            },
        );
        self.drain_if_ready(now_ms, output);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper passing submission fields"
    )]
    fn enqueue_parsed_commands(
        &mut self,
        now_ms: u64,
        first_id: CommandId,
        client: Option<ClientId>,
        source: CommandSource,
        caller: &OwnedCaller,
        commands: Vec<Command>,
        queue_limit: usize,
        output: &mut Output,
    ) {
        let immediate_unblock = is_immediate_wait_unblock(&commands)
            && match client {
                Some(cid) => self.queues.is_queue_idle_and_empty(QueueKey::Client(cid)),
                None if self.stores.cfg_finished() => self.queues.command_lines_settled(),
                None => self.queues.is_queue_idle_and_empty(QueueKey::Global),
            };
        if !immediate_unblock && self.total_queued().saturating_add(commands.len()) > queue_limit {
            push_error_reply(output, Some(first_id), b"command queue full".to_vec());
            return;
        }
        let extra_ids = u32::try_from(commands.len().saturating_sub(1)).unwrap_or(u32::MAX);
        if self.next_command_id.checked_add(extra_ids).is_none() {
            push_error_reply(output, None, b"command ids exhausted".to_vec());
            return;
        }
        let queue_client = self.submission_queue_client(client);
        let shared_current = SharedCurrent::new(FindState::empty());
        let mut group_map: Vec<(u32, u32)> = Vec::new();
        for (index, command) in commands.into_iter().enumerate() {
            let cmd_id = if index == 0 {
                first_id
            } else {
                self.allocate_command_id()
                    .expect("command id headroom checked")
            };
            let group = self.map_group(&mut group_map, command.group);
            self.queues.push_back(
                queue_client.queue_key(),
                QueueItem {
                    id: Some(cmd_id),
                    group,
                    queue_client,
                    source,
                    body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
                        command,
                        caller: caller.clone(),
                        current: shared_current.clone(),
                        event_key: KeyCode::NONE,
                        mouse_event: None,
                        hook_ctx: Box::new(QueueHookContext::default()),
                        source_file: None,
                        parse_verbose: false,
                        front_insert: false,
                        stage_batch: 0,
                    })),
                },
            );
        }
        let ends_command_line = source == CommandSource::Other
            && client
                .and_then(|cid| self.stores.client_store.get_mut(cid))
                .is_some_and(clients::ClientState::take_command_line_pending);
        if ends_command_line && self.total_queued() < queue_limit {
            self.queues.push_back(
                queue_client.queue_key(),
                QueueItem {
                    id: None,
                    group: 0,
                    queue_client,
                    source,
                    body: QueueItemBody::CommandLineDone,
                },
            );
        }
        self.drain_if_ready(now_ms, output);
    }

    pub(super) fn map_group(&mut self, map: &mut Vec<(u32, u32)>, parser_group: u32) -> u32 {
        if let Some(&(_, mapped)) = map.iter().find(|&&(raw, _)| raw == parser_group) {
            return mapped;
        }
        let fresh = self.allocate_group_id();
        map.push((parser_group, fresh));
        fresh
    }

    pub(super) fn apply_queue_effects(
        &mut self,
        frame: &SettledCommand,
        parent_group: u32,
        inserted: Vec<InsertedCommands>,
        queue_front: Vec<FrontInsert>,
        queue_back: Vec<BackAppend>,
    ) -> bool {
        let added = count_queue_additions(&inserted, &queue_front, &queue_back);
        if added == 0 {
            return true;
        }
        let queue_limit = self.stores.state.limits().queue_depth as usize;
        if self.total_queued().saturating_add(added) > queue_limit {
            self.release_unapplied_front_inserts(&queue_front);
            return false;
        }
        self.push_front_inserts(frame, queue_front);
        self.push_legacy_inserted(
            frame.id,
            parent_group,
            frame.queue_client,
            frame.command_source,
            &frame.caller,
            &frame.shared_current,
            frame.mouse_event,
            inserted,
        );
        self.push_back_appends(frame, queue_back);
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "forwards parent command metadata and mouse event to inserted commands"
    )]
    fn push_legacy_inserted(
        &mut self,
        id: Option<CommandId>,
        parent_group: u32,
        queue_client: QueueClient,
        command_source: CommandSource,
        caller: &OwnedCaller,
        parent_current: &SharedCurrent,
        mouse_event: Option<MouseEventData>,
        inserted: Vec<InsertedCommands>,
    ) {
        for batch in inserted.into_iter().rev() {
            let (batch_client, batch_source) = match batch.client {
                InsertClient::Inherit => (queue_client, command_source),
                InsertClient::Override(overridden) => (
                    QueueClient::from_connected(overridden),
                    CommandSource::Other,
                ),
            };
            let shared_current = match batch.client {
                InsertClient::Inherit if batch.current.is_empty() => parent_current.clone(),
                _ => SharedCurrent::new(batch.current),
            };
            let mut group_map: Vec<(u32, u32)> = Vec::new();
            for command in batch.commands.into_iter().rev() {
                let group = match batch.group {
                    InsertGroup::Inherit => parent_group,
                    InsertGroup::Ungrouped => 0,
                    InsertGroup::Fresh => self.map_group(&mut group_map, command.group),
                };
                self.queues.push_front(
                    batch_client.queue_key(),
                    QueueItem {
                        id,
                        group,
                        queue_client: batch_client,
                        source: batch_source,
                        body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
                            command,
                            caller: caller.clone(),
                            current: shared_current.clone(),
                            event_key: batch.event_key,
                            mouse_event,
                            hook_ctx: Box::new(QueueHookContext::default()),
                            source_file: None,
                            parse_verbose: false,
                            front_insert: false,
                            stage_batch: 0,
                        })),
                    },
                );
            }
        }
    }

    fn push_front_inserts(&mut self, frame: &SettledCommand, queue_front: Vec<FrontInsert>) {
        for entry in queue_front.into_iter().rev() {
            match entry {
                FrontInsert::Commands {
                    commands,
                    current,
                    source_file,
                    parse_verbose,
                } => self.push_front_commands(
                    frame,
                    commands,
                    current,
                    source_file.as_deref(),
                    parse_verbose,
                ),
                FrontInsert::Callback {
                    source_depth,
                    cfg_causes,
                    callback,
                } => self.push_front_callback(frame, source_depth, cfg_causes, callback),
                FrontInsert::KeyEvents { client, keys } => {
                    let queued = keys
                        .iter()
                        .position(|&key| key_meets_arrival_handler(&self.stores, client, key))
                        .unwrap_or(keys.len());
                    for (index, key) in keys.into_iter().enumerate().rev() {
                        let origin = if index < queued {
                            KeyEventOrigin::Arrived
                        } else {
                            KeyEventOrigin::Deferred
                        };
                        self.queues.push_front(
                            frame.queue_key(),
                            QueueItem {
                                id: None,
                                group: 0,
                                queue_client: frame.queue_client,
                                source: CommandSource::Other,
                                body: QueueItemBody::KeyEvent {
                                    target_client: client,
                                    key,
                                    origin,
                                    delivery: KeyDelivery::NotOffered,
                                },
                            },
                        );
                    }
                }
                FrontInsert::ParseError { message } => {
                    self.queues.push_front(
                        frame.queue_key(),
                        QueueItem {
                            id: None,
                            group: 0,
                            queue_client: frame.queue_client,
                            source: CommandSource::Other,
                            body: QueueItemBody::Boxed(Box::new(QueueBody::ParseError { message })),
                        },
                    );
                }
            }
        }
    }

    fn push_front_callback(
        &mut self,
        frame: &SettledCommand,
        source_depth: Option<SourceDepthOwner>,
        cfg_causes: Vec<Vec<u8>>,
        callback: QueueCallback,
    ) {
        for cause in cfg_causes {
            self.stores
                .push_cfg_cause(cause)
                .expect("cfg_causes room verified before flushing source-file causes");
        }
        self.queues.push_front(
            frame.queue_key(),
            QueueItem {
                id: frame.id,
                group: 0,
                queue_client: frame.queue_client,
                source: frame.command_source,
                body: QueueItemBody::Boxed(Box::new(QueueBody::Callback {
                    command: frame.command.clone(),
                    caller: frame.caller.clone(),
                    current: frame.shared_current.clone(),
                    source_file: frame.source_file.clone(),
                    parse_verbose: frame.parse_verbose,
                    source_depth,
                    callback,
                })),
            },
        );
    }

    fn push_front_commands(
        &mut self,
        frame: &SettledCommand,
        commands: Vec<Command>,
        current: FindState,
        source_file: Option<&[u8]>,
        parse_verbose: bool,
    ) {
        let shared_current = if source_file == frame.source_file.as_deref() {
            frame.shared_current.clone()
        } else {
            SharedCurrent::new(current)
        };
        let mapped = self.map_command_groups(commands);
        for (command, group) in mapped.into_iter().rev() {
            self.queues.push_front(
                frame.queue_key(),
                QueueItem {
                    id: frame.id,
                    group,
                    queue_client: frame.queue_client,
                    source: frame.command_source,
                    body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
                        command,
                        caller: frame.caller.clone(),
                        current: shared_current.clone(),
                        event_key: frame.event_key,
                        mouse_event: frame.mouse_event,
                        hook_ctx: Box::new(QueueHookContext::default()),
                        source_file: source_file.map(<[u8]>::to_vec),
                        parse_verbose,
                        front_insert: false,
                        stage_batch: 0,
                    })),
                },
            );
        }
    }

    pub(super) fn push_back_appends(
        &mut self,
        frame: &SettledCommand,
        queue_back: Vec<BackAppend>,
    ) {
        for entry in queue_back {
            match entry {
                BackAppend::Commands { client, commands } => {
                    if !self.client_is_alive(client) {
                        continue;
                    }
                    let queue_client = QueueClient::from_connected(client);
                    let caller = match client {
                        Some(_) => frame.caller.clone(),
                        None => OwnedCaller::default(),
                    };
                    let shared_current = SharedCurrent::new(FindState::empty());
                    let mapped = self.map_command_groups(commands);
                    for (command, group) in mapped {
                        self.queues.push_back(
                            queue_client.queue_key(),
                            QueueItem {
                                id: None,
                                group,
                                queue_client,
                                source: CommandSource::Other,
                                body: QueueItemBody::Boxed(Box::new(QueueBody::Command {
                                    command,
                                    caller: caller.clone(),
                                    current: shared_current.clone(),
                                    event_key: KeyCode::NONE,
                                    mouse_event: None,
                                    hook_ctx: Box::new(QueueHookContext::default()),
                                    source_file: None,
                                    parse_verbose: false,
                                    front_insert: false,
                                    stage_batch: 0,
                                })),
                            },
                        );
                    }
                }
                BackAppend::Callback { client, callback } => {
                    self.deferred_callbacks.push_back(DeferredCallback {
                        frame: clone_frame(frame),
                        client,
                        callback,
                    });
                }
            }
        }
    }

    pub(super) fn map_command_groups(&mut self, commands: Vec<Command>) -> Vec<(Command, u32)> {
        let mut group_map: Vec<(u32, u32)> = Vec::new();
        let mut out = Vec::with_capacity(commands.len());
        for command in commands {
            let group = self.map_group(&mut group_map, command.group);
            out.push((command, group));
        }
        out
    }

    pub(super) fn remove_group(&mut self, key: QueueKey, group: u32) {
        self.queues.remove_group(key, group);
    }

    fn allocate_command_id(&mut self) -> Option<CommandId> {
        let id = self.next_command_id;
        self.next_command_id = id.checked_add(1)?;
        Some(CommandId(id))
    }

    pub(super) fn allocate_request_id(&mut self) -> RequestId {
        allocate_request_id(&mut self.next_request_id)
    }

    pub(super) fn allocate_group_id(&mut self) -> u32 {
        let id = self.next_group_id;
        self.next_group_id = if id == u32::MAX { 1 } else { id + 1 };
        id
    }
}

fn check_command_size(arguments: &[&[u8]]) -> Result<(), Vec<u8>> {
    if arguments.len() > COMMAND_ARGUMENTS_MAX {
        return Err(format!("too many arguments (max {COMMAND_ARGUMENTS_MAX})").into_bytes());
    }
    let mut total_bytes: usize = 0;
    for arg in arguments {
        total_bytes = total_bytes.saturating_add(arg.len());
        if total_bytes > COMMAND_BYTES_MAX {
            return Err(format!("command too large (max {COMMAND_BYTES_MAX} bytes)").into_bytes());
        }
    }
    Ok(())
}

fn is_immediate_wait_unblock(commands: &[Command]) -> bool {
    matches!(
        commands,
        [cmd]
            if cmd.kind == CommandKind::WaitFor
                && cmd
                    .flags
                    .iter()
                    .any(|entry| matches!(entry.flag, b'S' | b'U') && entry.count > 0)
    )
}

pub(super) fn clone_frame(frame: &SettledCommand) -> SettledCommand {
    SettledCommand {
        id: frame.id,
        group: frame.group,
        client: frame.client,
        queue_client: frame.queue_client,
        exec_client: frame.exec_client,
        target_client: frame.target_client,
        command_source: frame.command_source,
        guard: None,
        caller: frame.caller.clone(),
        command: frame.command.clone(),
        current: frame.current,
        shared_current: frame.shared_current.clone(),
        source: frame.source,
        target: frame.target,
        event_key: frame.event_key,
        mouse_event: frame.mouse_event,
        hook_ctx: frame.hook_ctx.clone(),
        source_file: frame.source_file.clone(),
        parse_verbose: frame.parse_verbose,
        after_hook_fired: frame.after_hook_fired,
        resolved_facts: Vec::new(),
        resolved_facts_bytes: 0,
        fact_rounds: 0,
        saved_trace: Vec::new(),
        deferred_state_events: SavedStateEvents::empty(),
        deferred_effects: None,
        deferred_last_pane_meta_mut: None,
        deferred_buffer_events: Vec::new(),
        installed_popup: None,
    }
}

fn count_queue_additions(
    inserted: &[InsertedCommands],
    queue_front: &[FrontInsert],
    queue_back: &[BackAppend],
) -> usize {
    let mut total: usize = inserted.iter().map(|batch| batch.commands.len()).sum();
    for entry in queue_front {
        let count = match entry {
            FrontInsert::Commands { commands, .. } => commands.len(),
            FrontInsert::KeyEvents { keys, .. } => keys.len(),
            FrontInsert::Callback { .. } | FrontInsert::ParseError { .. } => 1,
        };
        total = total.saturating_add(count);
    }
    for entry in queue_back {
        let count = match entry {
            BackAppend::Commands { commands, .. } => commands.len(),
            BackAppend::Callback { .. } => 1,
        };
        total = total.saturating_add(count);
    }
    total
}
