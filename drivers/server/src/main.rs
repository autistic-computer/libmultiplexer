mod coverage;
mod host;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;
use std::time::Duration;

use host::{
    JOB_TIMEOUT_MS, RealHost, background_job_outside_for_argv, background_job_outside_for_text,
    program_is_missing,
};
use multiplexer_engine::{
    COMMAND_BYTES_MAX, Caller, ClientBytesKind, ClientKind, ClientPeer, Difference, EngineStartup,
    HostInfo, Input, PaneExitStatus, PaneFact, Reply, ReplyKind, TerminalFeatures,
};
use multiplexer_sim::{ClientMessage, HostedStep, Sim, StepOutcome};
use multiplexer_state::{ClientId, Limits, PaneId, SessionId};
use multiplexer_text::push_display;

const DRIVER_LIMITS: Limits = Limits {
    sessions: 256,
    windows: 512,
    links: 1_024,
    panes: 1_024,
    panes_per_window: 256,
    queue_depth: 1_024,
};

const REQUEST_LINE_BYTES_MAX: usize = 4 * 1024 * 1024;
const STORED_CONTEXT_BYTES_MAX: usize = 16 * 1024 * 1024;
const STORED_FILES_MAX: usize = 4_096;
const SUBMISSIONS_MAX: usize = 4_096;
const DEFAULT_CLIENT_WIDTH: u32 = 80;
const DEFAULT_CLIENT_HEIGHT: u32 = 24;
const DRIVER_EPOCH_MS: u64 = 1_700_000_000_000;
const PUSHED_PANE_SCREEN_VARS: &[&[u8]] = &[
    b"alternate_saved_x",
    b"alternate_saved_y",
    b"cursor_blinking",
    b"cursor_character",
    b"cursor_colour",
    b"cursor_shape",
    b"cursor_very_visible",
    b"history_added",
    b"history_collected",
    b"history_generation",
    b"insert_flag",
    b"origin_flag",
    b"pane_bg",
    b"pane_fg",
    b"pane_output_generation",
    b"pane_private_modes",
    b"pane_search_string",
    b"pane_tabs",
    b"pane_unseen_changes",
    b"scroll_region_lower",
    b"scroll_region_upper",
    b"synchronized_output_flag",
    b"wrap_flag",
];

const _: () = assert!(REQUEST_LINE_BYTES_MAX > COMMAND_BYTES_MAX * 2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CallerId {
    Cli,
    Client(u32),
}

impl CallerId {
    const fn client_id(self) -> Option<ClientId> {
        match self {
            Self::Cli => None,
            Self::Client(id) => Some(ClientId::new(id)),
        }
    }
}

struct CallerPaths {
    directory: Option<Vec<u8>>,
    home: Option<Vec<u8>>,
}

impl CallerPaths {
    fn bytes(&self) -> usize {
        self.directory.as_ref().map_or(0, Vec::len) + self.home.as_ref().map_or(0, Vec::len)
    }
}

#[derive(Clone, Copy)]
struct Submission {
    first: u32,
    end: u32,
    client: ClientId,
}

struct ReplyRouting<'a> {
    submissions: &'a VecDeque<Submission>,
    caller: Option<ClientId>,
}

impl ReplyRouting<'_> {
    fn waiting_owner(&self, reply: &Reply, live: &[ClientId]) -> Option<ClientId> {
        let id = reply.command?.raw();
        let owner = self
            .submissions
            .iter()
            .rev()
            .find(|submission| submission.first <= id && id < submission.end)?
            .client;
        (Some(owner) != self.caller && live.contains(&owner)).then_some(owner)
    }
}

struct RoutedLines<'a> {
    before: usize,
    client: ClientId,
    lines: Vec<&'a [u8]>,
}

#[derive(Default)]
struct StoredContext {
    callers: BTreeMap<CallerId, CallerPaths>,
    submissions: VecDeque<Submission>,
    caller_envs: BTreeMap<CallerId, Vec<(Vec<u8>, Vec<u8>)>>,
    files: BTreeMap<Vec<u8>, usize>,
    panes_with_input: BTreeSet<u32>,
    stored_bytes: usize,
    notes: bool,
    saw_format_job_syntax: bool,
    has_format_job: bool,
}

impl StoredContext {
    fn note_submission(&mut self, client: Option<ClientId>, first: u32, end: u32) {
        let Some(client) = client else {
            return;
        };
        if first == end {
            return;
        }
        if self.submissions.len() >= SUBMISSIONS_MAX {
            self.submissions.pop_front();
        }
        self.submissions
            .push_back(Submission { first, end, client });
    }

    fn set_caller(&mut self, client: CallerId, paths: CallerPaths) -> bool {
        let old_bytes = self.callers.get(&client).map_or(0, CallerPaths::bytes);
        let new_bytes = paths.bytes();
        let Some(total) = self.updated_total(old_bytes, new_bytes) else {
            return false;
        };
        self.callers.insert(client, paths);
        self.stored_bytes = total;
        true
    }

    fn set_caller_env(&mut self, client: CallerId, assignments: &[Vec<u8>]) -> bool {
        let pairs = parse_env_assignments(assignments);
        let old_bytes = self
            .caller_envs
            .get(&client)
            .map_or(0, |old| pair_list_len(old));
        let new_bytes = pair_list_len(&pairs);
        let Some(total) = self.updated_total(old_bytes, new_bytes) else {
            return false;
        };
        self.caller_envs.insert(client, pairs);
        self.stored_bytes = total;
        true
    }

    fn remove_caller(&mut self, client: CallerId) {
        if let Some(paths) = self.callers.remove(&client) {
            self.stored_bytes = self.stored_bytes.saturating_sub(paths.bytes());
        }
        if let Some(env) = self.caller_envs.remove(&client) {
            self.stored_bytes = self.stored_bytes.saturating_sub(pair_list_len(&env));
        }
    }

    fn track_file(&mut self, path: &[u8], contents_len: usize) -> bool {
        let existing = self.files.get(path).copied();
        if existing.is_none() && self.files.len() >= STORED_FILES_MAX {
            return false;
        }
        let old_bytes = existing.unwrap_or(0);
        let Some(new_bytes) = path.len().checked_add(contents_len) else {
            return false;
        };
        let Some(total) = self.updated_total(old_bytes, new_bytes) else {
            return false;
        };
        self.files.insert(path.to_vec(), new_bytes);
        self.stored_bytes = total;
        true
    }

    fn caller_parts(
        &self,
        client: CallerId,
    ) -> (Option<&[u8]>, Option<&[u8]>, Vec<(&[u8], &[u8])>) {
        let directory = self
            .callers
            .get(&client)
            .and_then(|paths| paths.directory.as_deref());
        let home = self
            .callers
            .get(&client)
            .and_then(|paths| paths.home.as_deref());
        let environment = self
            .caller_envs
            .get(&client)
            .map(|pairs| {
                pairs
                    .iter()
                    .map(|(k, v)| (k.as_slice(), v.as_slice()))
                    .collect()
            })
            .unwrap_or_default();
        (directory, home, environment)
    }

    fn updated_total(&self, old_bytes: usize, new_bytes: usize) -> Option<usize> {
        let base = self
            .stored_bytes
            .checked_sub(old_bytes)
            .expect("stored_bytes accounts for existing entries");
        let total = base.checked_add(new_bytes)?;
        (total <= STORED_CONTEXT_BYTES_MAX).then_some(total)
    }
}

enum ParsedRequest {
    Coverage,
    Reset {
        shell: Vec<u8>,
        editor: Option<Vec<u8>>,
        environment: Vec<Vec<u8>>,
    },
    Client {
        name: Vec<u8>,
        session: Option<u32>,
        utf8: bool,
    },
    Caller {
        client: CallerId,
        paths: CallerPaths,
    },
    CallerEnv {
        client: CallerId,
        assignments: Vec<Vec<u8>>,
    },
    File {
        path: Vec<u8>,
        contents: Vec<u8>,
    },
    Shell {
        command: Vec<u8>,
        status: i32,
        output: Vec<u8>,
    },
    Notes(bool),
    HostSpawnFails(Vec<u8>),
    HostNextPaneExits(i32),
    Run {
        client: CallerId,
        arguments: Vec<Vec<u8>>,
    },
    Text {
        client: CallerId,
        input: Vec<u8>,
    },
    AlertActivity(u32),
    AlertBell(u32),
    AlertTick(u32),
    Disconnect(u32),
    Event(Vec<u8>),
    State,
    Outside(&'static str),
}

enum LineRead {
    Eof,
    Line,
    TooLong,
}

struct Driver {
    sim: Sim,
    host: RealHost,
    context: StoredContext,
    differences_log: Option<OsString>,
    synced_started_panes: usize,
    next_pane_exit: Option<i32>,
}

impl Driver {
    fn new(differences_log: Option<OsString>) -> Self {
        Self::new_with_timeout(differences_log, Duration::from_millis(JOB_TIMEOUT_MS))
    }

    fn new_with_timeout(differences_log: Option<OsString>, job_timeout: Duration) -> Self {
        Self {
            sim: new_sim(&EngineStartup::default()),
            host: RealHost::new(job_timeout),
            context: StoredContext::default(),
            differences_log,
            synced_started_panes: 0,
            next_pane_exit: None,
        }
    }

    fn handle_line(&mut self, raw_line: &str, out: &mut Vec<u8>) -> io::Result<()> {
        out.clear();
        let fields: Vec<&str> = raw_line
            .split(' ')
            .map(trim_lean_ascii)
            .filter(|word| !word.is_empty())
            .collect();
        let Some(request) = parse_request(&fields) else {
            out.extend_from_slice(b"bad\n");
            return Ok(());
        };
        self.dispatch(request, raw_line, out)
    }

    fn dispatch(
        &mut self,
        request: ParsedRequest,
        raw_line: &str,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        match request {
            ParsedRequest::Coverage => coverage::write_coverage(out),
            ParsedRequest::Reset {
                shell,
                editor,
                environment,
            } => {
                self.host.reset(shell.clone(), editor.clone());
                let startup = EngineStartup {
                    shell,
                    editor,
                    time_zone: None,
                    global_environment: environment,
                };
                self.sim = new_sim(&startup);
                self.context = StoredContext::default();
                self.synced_started_panes = 0;
                self.next_pane_exit = None;
                out.extend_from_slice(b"ok\n");
            }
            ParsedRequest::Client {
                name,
                session,
                utf8,
            } => self.handle_client(&name, session, utf8, out),
            ParsedRequest::Caller { client, paths } => {
                let cli_paths = (client == CallerId::Cli)
                    .then(|| (paths.directory.clone(), paths.home.clone()));
                if let Some(key) = self.resolve_caller_key(client)
                    && self.context.set_caller(key, paths)
                {
                    if let Some((directory, home)) = cli_paths {
                        self.host.set_cli_paths(directory, home);
                    }
                    out.extend_from_slice(b"ok\n");
                } else {
                    out.extend_from_slice(b"bad\n");
                }
            }
            ParsedRequest::CallerEnv {
                client,
                assignments,
            } => {
                if let Some(key) = self.resolve_caller_key(client)
                    && self.context.set_caller_env(key, &assignments)
                {
                    if client == CallerId::Cli {
                        self.host
                            .set_cli_environment(parse_env_assignments(&assignments));
                    }
                    out.extend_from_slice(b"ok\n");
                } else {
                    out.extend_from_slice(b"bad\n");
                }
            }
            ParsedRequest::File { path, contents } => {
                if self.context.track_file(&path, contents.len()) {
                    self.host.set_virtual_file(path, contents);
                    out.extend_from_slice(b"ok\n");
                } else {
                    out.extend_from_slice(b"bad\n");
                }
            }
            ParsedRequest::Shell {
                command,
                status,
                output,
            } => {
                self.host.set_scripted_job(command, status, output);
                out.extend_from_slice(b"ok\n");
            }
            ParsedRequest::Notes(enabled) => {
                self.context.notes = enabled;
                out.extend_from_slice(b"ok\n");
            }
            ParsedRequest::HostSpawnFails(reason) => {
                self.sim.fail_next_start(&reason);
                out.extend_from_slice(b"ok\n");
            }
            ParsedRequest::HostNextPaneExits(code) => {
                self.next_pane_exit = Some(code);
                out.extend_from_slice(b"ok\n");
            }
            ParsedRequest::Run { client, arguments } => {
                self.handle_run(raw_line, client, &arguments, out)?;
            }
            ParsedRequest::Text { client, input } => {
                self.handle_text(raw_line, client, &input, out)?;
            }
            ParsedRequest::AlertActivity(pane) => {
                self.host.mark_pane_touched(PaneId::new(pane));
                let before_clients = self.live_client_ids();
                let now = self.sim.now_ms();
                let outcome = submit_hosted_step(
                    &mut self.sim,
                    &mut self.host,
                    &mut self.synced_started_panes,
                    Input::PaneActivity {
                        pane: PaneId::new(pane),
                        last_output_ms: now,
                    },
                );
                self.finish_hosted_step(raw_line, &before_clients, outcome, out)?;
            }
            ParsedRequest::AlertBell(pane) => {
                self.host.mark_pane_touched(PaneId::new(pane));
                let before_clients = self.live_client_ids();
                let now = self.sim.now_ms();
                let outcome = submit_hosted_step(
                    &mut self.sim,
                    &mut self.host,
                    &mut self.synced_started_panes,
                    Input::PaneBell {
                        pane: PaneId::new(pane),
                        last_output_ms: now,
                    },
                );
                self.finish_hosted_step(raw_line, &before_clients, outcome, out)?;
            }
            ParsedRequest::AlertTick(seconds) => {
                let before_clients = self.live_client_ids();
                self.sim
                    .advance_ms(u64::from(seconds).saturating_mul(1_000));
                let outcome = submit_hosted_step(
                    &mut self.sim,
                    &mut self.host,
                    &mut self.synced_started_panes,
                    Input::Deadline,
                );
                self.finish_hosted_step(raw_line, &before_clients, outcome, out)?;
            }
            ParsedRequest::Disconnect(id) => self.handle_disconnect(raw_line, id, out)?,
            ParsedRequest::Event(name) => {
                let before_clients = self.live_client_ids();
                let outcome = submit_hosted_step(
                    &mut self.sim,
                    &mut self.host,
                    &mut self.synced_started_panes,
                    Input::Event { name: &name },
                );
                self.finish_hosted_step(raw_line, &before_clients, outcome, out)?;
            }
            ParsedRequest::State => self.write_state(out),
            ParsedRequest::Outside(reason) => write_outside_reply(out, reason),
        }
        Ok(())
    }

    fn live_client_ids(&self) -> Vec<ClientId> {
        let mut ids = Vec::new();
        self.sim.engine().state().collect_clients(&mut ids);
        ids
    }

    fn resolve_caller_key(&self, client: CallerId) -> Option<CallerId> {
        match client {
            CallerId::Cli => Some(CallerId::Cli),
            CallerId::Client(pos) => self
                .live_client_ids()
                .get(usize::try_from(pos).ok()?)
                .copied()
                .map(|id| CallerId::Client(id.raw())),
        }
    }

    fn handle_client(&mut self, name: &[u8], session: Option<u32>, utf8: bool, out: &mut Vec<u8>) {
        let features = if utf8 {
            TerminalFeatures::UTF8
        } else {
            TerminalFeatures::NONE
        };
        let user = system_user();
        let peer = match system_uid() {
            Some(uid) => ClientPeer::Credentials {
                uid,
                gid: system_gid(),
                user: (!user.is_empty()).then_some(user),
            },
            None => ClientPeer::ServerOwner,
        };
        let HostedStep::Completed(step) = submit_hosted_step(
            &mut self.sim,
            &mut self.host,
            &mut self.synced_started_panes,
            Input::ClientConnected {
                name,
                tty: &[],
                kind: ClientKind::Control,
                session: session.map(SessionId::new),
                width: DEFAULT_CLIENT_WIDTH,
                height: DEFAULT_CLIENT_HEIGHT,
                features,
                peer,
            },
        ) else {
            out.extend_from_slice(b"bad\n");
            return;
        };
        if let Some(ReplyKind::ClientConnected { client }) =
            step.replies.first().map(|reply| &reply.kind)
            && let Some(pos) = self.live_client_ids().iter().position(|&id| id == *client)
        {
            push_display(out, format_args!("ok {pos}\n"));
        } else {
            out.extend_from_slice(b"bad\n");
        }
    }

    fn handle_disconnect(&mut self, raw_line: &str, id: u32, out: &mut Vec<u8>) -> io::Result<()> {
        let before_clients = self.live_client_ids();
        let Some(caller_key) = self.resolve_caller_key(CallerId::Client(id)) else {
            out.extend_from_slice(b"bad\n");
            return Ok(());
        };
        let real_id = caller_key
            .client_id()
            .expect("resolved client caller has id");
        let outcome = submit_hosted_step(
            &mut self.sim,
            &mut self.host,
            &mut self.synced_started_panes,
            Input::ClientDisconnected { client: real_id },
        );
        self.context.remove_caller(caller_key);
        self.finish_hosted_step(raw_line, &before_clients, outcome, out)
    }

    fn handle_run(
        &mut self,
        raw_line: &str,
        client: CallerId,
        arguments: &[Vec<u8>],
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let before_clients = self.live_client_ids();
        let Some(caller_key) = self.resolve_caller_key(client) else {
            out.extend_from_slice(b"bad\n");
            return Ok(());
        };
        let arg_refs: Vec<&[u8]> = arguments.iter().map(Vec::as_slice).collect();
        let (directory, home, env_pairs) = self.context.caller_parts(caller_key);
        if let Some(reason) = background_job_outside_for_argv(&arg_refs, home) {
            write_outside_reply(out, reason);
            return Ok(());
        }
        if self.context.has_format_job && mentions_format_job_expand(Some(arguments), None) {
            write_outside_reply(out, "format job timing is nondeterministic");
            return Ok(());
        }
        let jobs_before = self.sim.started_jobs().len();
        let captures_before = self.sim.capture_requests().len();
        let facts_before = self.sim.fact_queries().len();
        let caller = Caller {
            directory,
            home,
            environment: &env_pairs,
        };
        let input = Input::Command {
            client: caller_key.client_id(),
            caller,
            arguments: &arg_refs,
        };
        let cursor_before = self.sim.engine().command_cursor();
        let outcome = submit_command_hosted(
            &mut self.sim,
            &mut self.host,
            &mut self.synced_started_panes,
            &mut self.next_pane_exit,
            input,
        );
        let cursor_after = self.sim.engine().command_cursor();
        self.context
            .note_submission(caller_key.client_id(), cursor_before, cursor_after);
        self.finish_command_step(
            raw_line,
            &before_clients,
            caller_key.client_id(),
            outcome,
            Some(arguments),
            None,
            jobs_before,
            captures_before,
            facts_before,
            out,
        )
    }

    fn handle_text(
        &mut self,
        raw_line: &str,
        client: CallerId,
        input: &[u8],
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let before_clients = self.live_client_ids();
        let Some(caller_key) = self.resolve_caller_key(client) else {
            out.extend_from_slice(b"bad\n");
            return Ok(());
        };
        let (directory, home, env_pairs) = self.context.caller_parts(caller_key);
        if let Some(reason) = background_job_outside_for_text(input, home) {
            write_outside_reply(out, reason);
            return Ok(());
        }
        if self.context.has_format_job && mentions_format_job_expand(None, Some(input)) {
            write_outside_reply(out, "format job timing is nondeterministic");
            return Ok(());
        }
        let jobs_before = self.sim.started_jobs().len();
        let captures_before = self.sim.capture_requests().len();
        let facts_before = self.sim.fact_queries().len();
        let caller = Caller {
            directory,
            home,
            environment: &env_pairs,
        };
        let cmd_input = Input::CommandText {
            client: caller_key.client_id(),
            caller,
            text: input,
        };
        let cursor_before = self.sim.engine().command_cursor();
        let outcome = submit_command_hosted(
            &mut self.sim,
            &mut self.host,
            &mut self.synced_started_panes,
            &mut self.next_pane_exit,
            cmd_input,
        );
        let cursor_after = self.sim.engine().command_cursor();
        self.context
            .note_submission(caller_key.client_id(), cursor_before, cursor_after);
        self.finish_command_step(
            raw_line,
            &before_clients,
            caller_key.client_id(),
            outcome,
            None,
            Some(input),
            jobs_before,
            captures_before,
            facts_before,
            out,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_command_step(
        &mut self,
        raw_line: &str,
        before_clients: &[ClientId],
        caller: Option<ClientId>,
        outcome: HostedStep,
        arguments: Option<&[Vec<u8>]>,
        text: Option<&[u8]>,
        jobs_before: usize,
        captures_before: usize,
        facts_before: usize,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let has_job_syntax = mentions_bytes(arguments, text, b"#(");
        if has_job_syntax {
            self.context.saw_format_job_syntax = true;
        }
        if self.sim.started_jobs().len() > jobs_before
            && (has_job_syntax
                || (self.context.saw_format_job_syntax
                    && mentions_format_job_expand(arguments, text)))
        {
            self.context.has_format_job = true;
            self.host.set_has_format_job(true);
        }
        let step = match outcome {
            HostedStep::Completed(step) => step,
            HostedStep::Outside(reason) => {
                write_outside_reply(out, &reason);
                return Ok(());
            }
        };
        if self.pane_writes_affect_alerts(&step) {
            write_outside_reply(out, "pane output affects alerts or hooks");
            return Ok(());
        }
        if caller.is_some() && self.sim.engine().has_session_awaiting_unattached_sweep() {
            write_outside_reply(out, "destroy-unattached");
            return Ok(());
        }
        if self.sim.engine().has_rename_waiting_for_interval() {
            write_outside_reply(out, "automatic rename needs the 500 ms timer");
            return Ok(());
        }
        if self.queries_live_pane_current_command(arguments, text) {
            write_outside_reply(out, "pane_current_command needs pane process");
            return Ok(());
        }
        for write in &step.pane_writes {
            if !write.data.is_empty() {
                self.context.panes_with_input.insert(write.pane.raw());
                self.host.mark_pane_touched(write.pane);
                let queried_same_pane = self.sim.capture_requests()[captures_before..]
                    .iter()
                    .any(|req| req.pane == write.pane)
                    || self.sim.fact_queries()[facts_before..]
                        .iter()
                        .flatten()
                        .any(|query| query.pane == write.pane);
                if queried_same_pane {
                    write_outside_reply(out, "pane output affects pane content query");
                    return Ok(());
                }
            }
        }
        if let Some(reason) = self.queries_unknown_pane_fact(arguments, text) {
            write_outside_reply(out, reason);
            return Ok(());
        }
        if default_list_panes_history_output(&step, arguments, text) {
            write_outside_reply(out, "history_bytes needs pane history");
            return Ok(());
        }
        self.log_differences(raw_line, &step.differences)?;
        let routing = ReplyRouting {
            submissions: &self.context.submissions,
            caller,
        };
        write_step_reply(&step, self.context.notes, before_clients, &routing, out);
        Ok(())
    }

    fn finish_hosted_step(
        &mut self,
        raw_line: &str,
        before_clients: &[ClientId],
        outcome: HostedStep,
        out: &mut Vec<u8>,
    ) -> io::Result<()> {
        let step = match outcome {
            HostedStep::Completed(step) => step,
            HostedStep::Outside(reason) => {
                write_outside_reply(out, &reason);
                return Ok(());
            }
        };
        self.log_differences(raw_line, &step.differences)?;
        let routing = ReplyRouting {
            submissions: &self.context.submissions,
            caller: None,
        };
        write_step_reply(&step, self.context.notes, before_clients, &routing, out);
        Ok(())
    }

    fn pane_writes_affect_alerts(&self, step: &StepOutcome) -> bool {
        let engine = self.sim.engine();
        step.pane_writes
            .iter()
            .any(|write| engine.pane_write_affects_alerts(write.pane, &write.data))
    }

    fn queries_live_pane_current_command(
        &self,
        arguments: Option<&[Vec<u8>]>,
        text: Option<&[u8]>,
    ) -> bool {
        if self.context.panes_with_input.is_empty() {
            return false;
        }
        let needle = b"pane_current_command";
        let mentions = match (arguments, text) {
            (Some(args), _) => args
                .iter()
                .any(|arg| arg.windows(needle.len()).any(|w| w == needle)),
            (None, Some(raw)) => raw.windows(needle.len()).any(|w| w == needle),
            _ => false,
        };
        if !mentions {
            return false;
        }
        let state = self.sim.engine().state();
        self.context
            .panes_with_input
            .iter()
            .any(|&raw_id| state.pane(PaneId::new(raw_id)).is_some())
    }

    fn queries_unknown_pane_fact(
        &self,
        arguments: Option<&[Vec<u8>]>,
        text: Option<&[u8]>,
    ) -> Option<&'static str> {
        if is_list_buffers_command(arguments, text) {
            return None;
        }
        if mentions_bytes(arguments, text, b"history_bytes") {
            return Some("history_bytes needs pane history");
        }
        let engine = self.sim.engine();
        if mentions_bytes(arguments, text, b"history_generation")
            && self.host.has_live_unknown_history_gen_pane(engine)
        {
            return Some("pane fact needs pane screen");
        }
        if PUSHED_PANE_SCREEN_VARS
            .iter()
            .any(|&var| mentions_bytes(arguments, text, var))
            && self.host.has_live_touched_pane(engine)
        {
            return Some("pane fact needs pane screen");
        }
        None
    }

    fn log_differences(&self, raw_line: &str, differences: &[Difference]) -> io::Result<()> {
        if !differences.is_empty()
            && let Some(path) = self.differences_log.as_deref()
        {
            let cli_paths = self.context.callers.get(&CallerId::Cli);
            let cwd = cli_paths.and_then(|paths| paths.directory.as_deref());
            let home = cli_paths.and_then(|paths| paths.home.as_deref());
            append_difference_log(path, cwd, home, raw_line, differences)?;
        }
        Ok(())
    }

    fn write_state(&self, out: &mut Vec<u8>) {
        let state = self.sim.engine().state();
        push_display(
            out,
            format_args!(
                "sessions={} clients={} buffers={}\n",
                state.session_count(),
                state.client_count(),
                self.sim.engine().buffers().len(),
            ),
        );
        let mut sessions = Vec::new();
        state.collect_sessions(&mut sessions);
        for sid in sessions {
            if let Some(session) = state.session(sid) {
                push_display(
                    out,
                    format_args!(
                        "session {} name={} windows={}\n",
                        session.id,
                        String::from_utf8_lossy(session.name),
                        session.window_count,
                    ),
                );
            }
        }
        out.extend_from_slice(b".\n");
    }
}

fn main() -> ExitCode {
    let differences_log = env::var_os("MUX_DIFFERENCES_LOG").filter(|value| !value.is_empty());
    let mut driver = Driver::new(differences_log);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line_bytes = Vec::with_capacity(256);
    let mut reply = Vec::with_capacity(256);

    loop {
        let status = match read_bounded_line(&mut reader, &mut line_bytes, REQUEST_LINE_BYTES_MAX) {
            Ok(status) => status,
            Err(error) => {
                eprintln!("stdin read error: {error}");
                return ExitCode::from(1);
            }
        };
        match status {
            LineRead::Eof => return ExitCode::SUCCESS,
            LineRead::TooLong => {
                reply.clear();
                reply.extend_from_slice(b"bad\n");
            }
            LineRead::Line => {
                if let Ok(text) = std::str::from_utf8(&line_bytes) {
                    let raw_line = text.trim_end_matches(['\r', '\n']);
                    if let Err(error) = driver.handle_line(raw_line, &mut reply) {
                        eprintln!("differences log error: {error}");
                        return ExitCode::from(1);
                    }
                } else {
                    reply.clear();
                    reply.extend_from_slice(b"bad\n");
                }
            }
        }
        if let Err(error) = writer.write_all(&reply).and_then(|()| writer.flush()) {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<LineRead> {
    buf.clear();
    let mut overflowed = false;
    let mut saw_any = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            if !saw_any {
                return Ok(LineRead::Eof);
            }
            return Ok(if overflowed {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
        saw_any = true;
        let (take, found_newline) = match chunk.iter().position(|&byte| byte == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (chunk.len(), false),
        };
        if !overflowed {
            if buf.len().saturating_add(take) <= max_bytes {
                buf.extend_from_slice(&chunk[..take]);
            } else {
                buf.clear();
                overflowed = true;
            }
        }
        reader.consume(take);
        if found_newline {
            return Ok(if overflowed {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
    }
}

fn parse_request(fields: &[&str]) -> Option<ParsedRequest> {
    let (&verb, rest) = fields.split_first()?;
    match verb {
        "coverage" => rest.is_empty().then_some(ParsedRequest::Coverage),
        "reset" => parse_reset(rest),
        "client" => parse_client(rest, true),
        "client-bytes" => parse_client(rest, false),
        "caller" => parse_caller(rest),
        "caller-env" => parse_caller_env(rest),
        "file" => parse_file(rest),
        "shell" => parse_shell(rest),
        "notes" => match rest {
            ["on"] => Some(ParsedRequest::Notes(true)),
            ["off"] => Some(ParsedRequest::Notes(false)),
            _ => None,
        },
        "host-spawn-fails" => {
            let [reason_tok] = rest else {
                return None;
            };
            Some(ParsedRequest::HostSpawnFails(decode_hex(reason_tok)?))
        }
        "host-next-pane-exits" => {
            let [code_tok] = rest else {
                return None;
            };
            code_tok
                .parse::<i32>()
                .ok()
                .map(ParsedRequest::HostNextPaneExits)
        }
        "run" => parse_run(rest),
        "text" => parse_text(rest),
        "disconnect" => {
            let [client_tok] = rest else {
                return None;
            };
            parse_decimal_u32(client_tok).map(ParsedRequest::Disconnect)
        }
        "alert-activity" => {
            let [pane_tok] = rest else {
                return None;
            };
            parse_decimal_u32(pane_tok).map(ParsedRequest::AlertActivity)
        }
        "alert-bell" => {
            let [pane_tok] = rest else {
                return None;
            };
            parse_decimal_u32(pane_tok).map(ParsedRequest::AlertBell)
        }
        "alert-tick" => {
            let [seconds_tok] = rest else {
                return None;
            };
            parse_decimal_u32(seconds_tok).map(ParsedRequest::AlertTick)
        }
        "event" => {
            let [name_tok] = rest else {
                return None;
            };
            decode_hex(name_tok).map(ParsedRequest::Event)
        }
        "state" => rest.is_empty().then_some(ParsedRequest::State),
        _ => parse_outside_request(verb, rest),
    }
}

fn parse_reset(args: &[&str]) -> Option<ParsedRequest> {
    let (&shell_tok, tail) = args.split_first()?;
    let (&editor_tok, env_toks) = tail.split_first()?;
    let shell = decode_hex(shell_tok)?;
    let editor = decode_editor(editor_tok).ok()?;
    let environment = decode_hex_list(env_toks)?;
    Some(ParsedRequest::Reset {
        shell,
        editor,
        environment,
    })
}

fn parse_client(args: &[&str], utf8: bool) -> Option<ParsedRequest> {
    let [name_tok, session_tok] = args else {
        return None;
    };
    let name = decode_hex(name_tok)?;
    let session = decode_optional_u32(session_tok).ok()?;
    Some(ParsedRequest::Client {
        name,
        session,
        utf8,
    })
}

fn parse_caller(args: &[&str]) -> Option<ParsedRequest> {
    let [client_tok, dir_tok, home_tok] = args else {
        return None;
    };
    let client = decode_client(client_tok)?;
    let directory = decode_optional_hex(dir_tok).ok()?;
    let home = decode_optional_hex(home_tok).ok()?;
    Some(ParsedRequest::Caller {
        client,
        paths: CallerPaths { directory, home },
    })
}

fn parse_caller_env(args: &[&str]) -> Option<ParsedRequest> {
    let (&client_tok, env_toks) = args.split_first()?;
    let client = decode_client(client_tok)?;
    let assignments = decode_hex_list(env_toks)?;
    Some(ParsedRequest::CallerEnv {
        client,
        assignments,
    })
}

fn parse_file(args: &[&str]) -> Option<ParsedRequest> {
    let [path_tok, content_tok] = args else {
        return None;
    };
    Some(ParsedRequest::File {
        path: decode_hex(path_tok)?,
        contents: decode_hex(content_tok)?,
    })
}

fn parse_shell(args: &[&str]) -> Option<ParsedRequest> {
    let (&command_tok, tail) = args.split_first()?;
    let (&status_tok, output_toks) = tail.split_first()?;
    let command = decode_hex(command_tok)?;
    let status_u32 = parse_decimal_u32(status_tok)?;
    let status = i32::try_from(status_u32).ok()?;
    let lines = decode_hex_list(output_toks)?;
    let mut output = Vec::new();
    for line in lines {
        output.extend_from_slice(&line);
        output.push(b'\n');
    }
    Some(ParsedRequest::Shell {
        command,
        status,
        output,
    })
}

fn parse_run(args: &[&str]) -> Option<ParsedRequest> {
    let (&client_tok, command_toks) = args.split_first()?;
    let client = decode_client(client_tok)?;
    let arguments = decode_hex_list(command_toks)?;
    Some(ParsedRequest::Run { client, arguments })
}

fn parse_text(args: &[&str]) -> Option<ParsedRequest> {
    let [client_tok, input_tok] = args else {
        return None;
    };
    let client = decode_client(client_tok)?;
    let input = decode_hex(input_tok)?;
    Some(ParsedRequest::Text { client, input })
}

fn parse_outside_request(verb: &str, rest: &[&str]) -> Option<ParsedRequest> {
    let (valid, reason) = match (verb, rest) {
        ("reset-owner", [shell, editor, owner]) => (
            is_valid_hex(shell)
                && (*editor == "none" || is_valid_hex(editor))
                && is_decimal_nat(owner),
            "reset-owner is not built",
        ),
        ("accept", [name, session, uid, gid, kind]) => (
            is_valid_hex(name)
                && is_optional_nat(session)
                && is_decimal_nat(uid)
                && is_optional_nat(gid)
                && matches!(*kind, "control" | "terminal"),
            "accept is not built",
        ),
        ("account", [kind, id, name]) => (
            matches!(*kind, "group" | "user") && is_decimal_nat(id) && is_valid_hex(name),
            "account is not built",
        ),
        ("lock-activity", [session, now]) => (
            is_decimal_nat(session) && is_decimal_nat(now),
            "lock-activity is not built",
        ),
        ("lock-expire", [session, now]) => (
            is_decimal_nat(session) && is_decimal_nat(now),
            "lock-expire is not built",
        ),
        ("unlock", [client, now, kind, length]) => (
            is_decimal_nat(client)
                && is_decimal_nat(now)
                && matches!(*kind, "live" | "dead")
                && is_decimal_nat(length),
            "unlock is not built",
        ),
        _ => return None,
    };
    valid.then_some(ParsedRequest::Outside(reason))
}

fn system_hostname() -> &'static [u8] {
    static HOSTNAME: OnceLock<Vec<u8>> = OnceLock::new();
    HOSTNAME.get_or_init(|| {
        if let Ok(bytes) = fs::read("/proc/sys/kernel/hostname") {
            let trimmed = bytes.trim_ascii_end();
            if !trimmed.is_empty() {
                return trimmed.to_vec();
            }
        }
        if let Ok(out) = Command::new("hostname").output()
            && out.status.success()
        {
            let trimmed = out.stdout.trim_ascii_end();
            if !trimmed.is_empty() {
                return trimmed.to_vec();
            }
        }
        Vec::new()
    })
}

fn system_uid() -> Option<u32> {
    static UID: OnceLock<Option<u32>> = OnceLock::new();
    *UID.get_or_init(|| {
        let out = Command::new("id").arg("-u").output().ok()?;
        if !out.status.success() {
            return None;
        }
        std::str::from_utf8(out.stdout.trim_ascii())
            .ok()?
            .parse::<u32>()
            .ok()
    })
}

fn system_gid() -> Option<u32> {
    static GID: OnceLock<Option<u32>> = OnceLock::new();
    *GID.get_or_init(|| {
        let out = Command::new("id").arg("-g").output().ok()?;
        if !out.status.success() {
            return None;
        }
        std::str::from_utf8(out.stdout.trim_ascii())
            .ok()?
            .parse::<u32>()
            .ok()
    })
}

fn system_user() -> &'static [u8] {
    static USER: OnceLock<Vec<u8>> = OnceLock::new();
    USER.get_or_init(|| {
        if let Ok(out) = Command::new("id").arg("-un").output()
            && out.status.success()
        {
            let trimmed = out.stdout.trim_ascii_end();
            if !trimmed.is_empty() {
                return trimmed.to_vec();
            }
        }
        Vec::new()
    })
}

fn new_sim(startup: &EngineStartup) -> Sim {
    let mut sim = Sim::try_new_with_startup(DRIVER_LIMITS, startup)
        .expect("driver limits are within workspace maximums");
    let host = system_hostname();
    let uid = system_uid();
    let user = system_user();
    if !host.is_empty() || uid.is_some() || !user.is_empty() {
        sim.set_host_info(HostInfo {
            host: host.to_vec(),
            uid,
            user: user.to_vec(),
            ..HostInfo::default()
        });
    }
    sim.advance_ms(DRIVER_EPOCH_MS);
    sim
}

fn parse_env_assignments(assignments: &[Vec<u8>]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::with_capacity(assignments.len());
    for entry in assignments {
        if let Some(pos) = entry.iter().position(|&byte| byte == b'=') {
            out.push((entry[..pos].to_vec(), entry[pos + 1..].to_vec()));
        }
    }
    out
}

fn pair_list_len(items: &[(Vec<u8>, Vec<u8>)]) -> usize {
    items.iter().map(|(k, v)| k.len() + v.len()).sum()
}

fn trim_lean_ascii(token: &str) -> &str {
    token.trim_matches(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r'))
}

fn reply_body_lines(reply: &Reply) -> Vec<&[u8]> {
    match &reply.kind {
        ReplyKind::Ok { lines } | ReplyKind::ExitStatus { lines, .. } => {
            lines.iter().map(Vec::as_slice).collect()
        }
        ReplyKind::OkRaw { data } => {
            let mut lines: Vec<&[u8]> = data.split(|&byte| byte == b'\n').collect();
            if lines.last().is_some_and(|line| line.is_empty()) {
                lines.pop();
            }
            lines
        }
        ReplyKind::Error { message } if !message.is_empty() => vec![message.as_slice()],
        ReplyKind::Error { .. }
        | ReplyKind::NotBuilt { .. }
        | ReplyKind::ClientConnected { .. } => Vec::new(),
    }
}

fn guard_line_positions(
    client_bytes: &[ClientMessage],
    client: ClientId,
    tags: &[&[u8]],
) -> Vec<usize> {
    client_bytes
        .iter()
        .enumerate()
        .filter(|(_, msg)| {
            msg.client == client
                && msg.kind == ClientBytesKind::Control
                && tags.iter().any(|tag| msg.data.starts_with(tag))
        })
        .map(|(index, _)| index)
        .collect()
}

fn route_waiting_replies<'a>(
    waiting: &[(ClientId, &'a Reply)],
    client_bytes: &[ClientMessage],
) -> Vec<RoutedLines<'a>> {
    let mut owners: Vec<ClientId> = waiting.iter().map(|&(owner, _)| owner).collect();
    owners.sort_unstable();
    owners.dedup();
    let mut routed = Vec::new();
    for owner in owners {
        let replies: Vec<&Reply> = waiting
            .iter()
            .filter(|&&(client, _)| client == owner)
            .map(|&(_, reply)| reply)
            .collect();
        let closes = guard_line_positions(client_bytes, owner, &[b"%end ", b"%error "]);
        let first_open = guard_line_positions(client_bytes, owner, &[b"%begin "])
            .first()
            .copied()
            .unwrap_or(client_bytes.len());
        let closed_earlier = replies.len().saturating_sub(closes.len());
        let closes_of_others = closes.len().saturating_sub(replies.len());
        for (index, reply) in replies.into_iter().enumerate() {
            let lines = reply_body_lines(reply);
            if lines.is_empty() {
                continue;
            }
            let before = if index < closed_earlier {
                first_open
            } else {
                closes[closes_of_others + index - closed_earlier]
            };
            routed.push(RoutedLines {
                before,
                client: owner,
                lines,
            });
        }
    }
    routed
}

fn write_note(out: &mut Vec<u8>, before_clients: &[ClientId], client: ClientId, data: &[u8]) {
    let pos = before_clients
        .iter()
        .position(|&id| id == client)
        .map_or(client.raw(), |idx| {
            u32::try_from(idx).expect("client index fits u32")
        });
    push_display(out, format_args!("note {pos} "));
    write_hex(out, data);
    out.push(b'\n');
}

fn write_notes(
    step: &StepOutcome,
    before_clients: &[ClientId],
    waiting: &[(ClientId, &Reply)],
    lifted: &[bool],
    out: &mut Vec<u8>,
) {
    let routed = route_waiting_replies(waiting, &step.client_bytes);
    for index in 0..=step.client_bytes.len() {
        for entry in routed.iter().filter(|entry| entry.before == index) {
            for line in &entry.lines {
                write_note(out, before_clients, entry.client, line);
            }
        }
        if let Some(msg) = step.client_bytes.get(index)
            && msg.kind == ClientBytesKind::Control
            && !lifted.get(index).copied().unwrap_or(false)
        {
            write_note(out, before_clients, msg.client, &msg.data);
        }
    }
}

enum CallerPiece<'a> {
    Line(&'a [u8]),
    Error(&'a [u8]),
    OwnReply,
    EventReply,
}

#[derive(Default)]
struct CallerBlocks<'a> {
    pieces: Vec<CallerPiece<'a>>,
    had_error: bool,
    lifted: Vec<bool>,
}

fn lift_caller_blocks(
    client_bytes: &[ClientMessage],
    caller: Option<ClientId>,
) -> CallerBlocks<'_> {
    let mut blocks = CallerBlocks {
        lifted: vec![false; client_bytes.len()],
        ..CallerBlocks::default()
    };
    let Some(caller) = caller else {
        return blocks;
    };
    let mut open: Option<&[u8]> = None;
    let mut block: Vec<usize> = Vec::new();
    for (index, msg) in client_bytes.iter().enumerate() {
        if msg.client != caller || msg.kind != ClientBytesKind::Control {
            continue;
        }
        let line = msg.data.as_slice();
        let Some(rest) = open else {
            if let Some(rest) = line.strip_prefix(b"%begin ")
                && (rest.ends_with(b" 0") || rest.ends_with(b" 1"))
            {
                open = Some(rest);
                block.clear();
            } else if let Some(rest) = line
                .strip_prefix(b"%end ")
                .or_else(|| line.strip_prefix(b"%error "))
                && rest.ends_with(b" 1")
            {
                blocks.pieces.push(CallerPiece::OwnReply);
            }
            continue;
        };
        if line.strip_prefix(b"%end ") == Some(rest) {
            blocks.lift(client_bytes, &block);
            blocks.close(rest);
            open = None;
        } else if line.strip_prefix(b"%error ") == Some(rest) {
            blocks.had_error = true;
            match block.as_slice() {
                [] => {}
                [only] if client_bytes[*only].data.starts_with(b"parse error: ") => {}
                [init @ .., last] => {
                    blocks.lift(client_bytes, init);
                    blocks.lifted[*last] = true;
                    blocks
                        .pieces
                        .push(CallerPiece::Error(&client_bytes[*last].data));
                }
            }
            blocks.close(rest);
            open = None;
        } else {
            block.push(index);
        }
    }
    if open.is_some() {
        blocks.lift(client_bytes, &block);
    }
    blocks
}

impl<'a> CallerBlocks<'a> {
    fn lift(&mut self, client_bytes: &'a [ClientMessage], block: &[usize]) {
        for &index in block {
            self.lifted[index] = true;
            self.pieces
                .push(CallerPiece::Line(&client_bytes[index].data));
        }
    }

    fn close(&mut self, rest: &[u8]) {
        self.pieces.push(if rest.ends_with(b" 1") {
            CallerPiece::OwnReply
        } else {
            CallerPiece::EventReply
        });
    }
}

#[derive(Default)]
struct ReplyBody<'a> {
    lines: Vec<&'a [u8]>,
    errors: Vec<&'a [u8]>,
    had_error: bool,
    raw_stdout: bool,
}

impl<'a> ReplyBody<'a> {
    fn add(&mut self, reply: &'a Reply) {
        match &reply.kind {
            ReplyKind::Ok { lines } => self.lines.extend(lines.iter().map(Vec::as_slice)),
            ReplyKind::OkRaw { data } => {
                self.lines.push(data.as_slice());
                self.raw_stdout = true;
            }
            ReplyKind::Error { message } => {
                self.had_error = true;
                if !message.is_empty() {
                    self.errors.push(message.as_slice());
                }
            }
            ReplyKind::ExitStatus { lines, status } => {
                self.lines.extend(lines.iter().map(Vec::as_slice));
                if *status != 0 {
                    self.had_error = true;
                }
            }
            ReplyKind::NotBuilt { .. } | ReplyKind::ClientConnected { .. } => {}
        }
    }
}

fn write_step_reply(
    step: &StepOutcome,
    notes_enabled: bool,
    before_clients: &[ClientId],
    routing: &ReplyRouting<'_>,
    out: &mut Vec<u8>,
) {
    if let Some(reason) = step.replies.iter().find_map(|reply| match &reply.kind {
        ReplyKind::NotBuilt { reason } => Some(reason),
        _ => None,
    }) {
        out.extend_from_slice(b"outside ");
        write_ascii_reason(out, reason);
        out.push(b'\n');
        return;
    }
    let blocks = lift_caller_blocks(&step.client_bytes, routing.caller);
    let mut waiting: Vec<(ClientId, &Reply)> = Vec::new();
    let mut mine: Vec<&Reply> = Vec::new();
    for reply in &step.replies {
        match routing.waiting_owner(reply, before_clients) {
            Some(owner) => waiting.push((owner, reply)),
            None => mine.push(reply),
        }
    }
    let mut body = ReplyBody {
        had_error: blocks.had_error,
        ..ReplyBody::default()
    };
    let mut used = vec![false; mine.len()];
    let mut own = (0..mine.len()).filter(|&at| mine[at].command.is_some());
    let mut event = (0..mine.len()).filter(|&at| mine[at].command.is_none());
    for piece in &blocks.pieces {
        let next = match piece {
            CallerPiece::Line(line) => {
                body.lines.push(line);
                continue;
            }
            CallerPiece::Error(line) => {
                body.errors.push(line);
                continue;
            }
            CallerPiece::OwnReply => own.next(),
            CallerPiece::EventReply => event.next(),
        };
        if let Some(at) = next {
            used[at] = true;
            body.add(mine[at]);
        }
    }
    for (at, reply) in mine.iter().enumerate() {
        if !used[at] {
            body.add(reply);
        }
    }

    if body.had_error {
        let mut combined = Vec::new();
        for (index, msg) in body.errors.iter().enumerate() {
            if index > 0 {
                combined.push(b'\n');
            }
            combined.extend_from_slice(msg);
        }
        push_display(out, format_args!("error {} ", body.lines.len()));
        write_hex(out, &combined);
        out.push(b'\n');
    } else {
        push_display(out, format_args!("ok {}\n", body.lines.len()));
    }
    for line in &body.lines {
        write_hex(out, line);
        out.push(b'\n');
    }
    for write in &step.pane_writes {
        push_display(out, format_args!("sent {} ", write.pane.raw()));
        write_hex(out, &write.data);
        out.push(b'\n');
    }
    if notes_enabled {
        write_notes(step, before_clients, &waiting, &blocks.lifted, out);
    }
    if body.raw_stdout {
        out.extend_from_slice(b"stdout-raw\n");
    }
    out.extend_from_slice(b".\n");
}

fn submit_hosted_step(
    sim: &mut Sim,
    host: &mut RealHost,
    synced_started_panes: &mut usize,
    input: Input<'_>,
) -> HostedStep {
    let outcome = sim.submit_input_with(input, host);
    sync_started_pane_facts(sim, host, synced_started_panes);
    outcome
}

fn sync_started_pane_facts(sim: &mut Sim, host: &RealHost, synced_started_panes: &mut usize) {
    let total = sim.started_panes().len();
    if *synced_started_panes >= total {
        return;
    }
    let pending: Vec<(PaneId, Option<Vec<u8>>)> = sim.started_panes()[*synced_started_panes..total]
        .iter()
        .map(|started| (started.pane, started.directory.clone()))
        .collect();
    *synced_started_panes = total;
    for (pane, directory) in pending {
        if sim.engine().state().pane(pane).is_none() {
            continue;
        }
        let cwd = host.resolve_pane_cwd(directory.as_deref());
        let step = sim.submit_input(Input::PaneFact {
            pane,
            fact: PaneFact::WorkingDirectory(&cwd),
        });
        assert!(
            matches!(
                step.replies.as_slice(),
                [reply] if matches!(&reply.kind, ReplyKind::Ok { lines } if lines.is_empty())
            ),
            "pushing working directory fact for live pane {pane} failed: {:?}",
            step.replies
        );
    }
}

fn submit_command_hosted(
    sim: &mut Sim,
    host: &mut RealHost,
    synced_started_panes: &mut usize,
    next_pane_exit: &mut Option<i32>,
    input: Input<'_>,
) -> HostedStep {
    let started_before = sim.started_panes().len();
    let mut step = match submit_hosted_step(sim, host, synced_started_panes, input) {
        HostedStep::Completed(step) => step,
        HostedStep::Outside(reason) => return HostedStep::Outside(reason),
    };
    let mut scripted_pane = None;
    if let Some(code) = next_pane_exit.take()
        && sim.started_panes().len() > started_before
        && let Some(started) = sim.started_panes().last()
    {
        let status = if code >= 0 {
            PaneExitStatus::Exited(code)
        } else {
            PaneExitStatus::Signaled(code.saturating_neg())
        };
        let exited_pane = started.pane;
        scripted_pane = Some(exited_pane);
        host.mark_pane_touched(exited_pane);
        let exit_input = Input::PaneExited {
            pane: exited_pane,
            status,
        };
        match submit_hosted_step(sim, host, synced_started_panes, exit_input) {
            HostedStep::Completed(next) => merge_step_outcome(&mut step, next),
            HostedStep::Outside(reason) => return HostedStep::Outside(reason),
        }
    }
    let state = sim.engine().state();
    if sim
        .started_panes()
        .iter()
        .skip(started_before)
        .any(|started| {
            Some(started.pane) != scripted_pane
                && state.pane_detail(started.pane).is_some()
                && program_is_missing(started.mode, &started.arguments, &started.environment)
        })
    {
        return HostedStep::Outside("pane program not found".to_owned());
    }
    while step.replies.is_empty() {
        let Some(deadline_ms) = sim.engine().delayed_job_deadline() else {
            break;
        };
        let delta = deadline_ms.saturating_sub(sim.now_ms());
        if delta > host.job_timeout_ms() {
            return HostedStep::Outside("delayed run-shell exceeded timeout".to_owned());
        }
        sim.advance_ms(delta);
        match submit_hosted_step(sim, host, synced_started_panes, Input::Deadline) {
            HostedStep::Completed(next) => merge_step_outcome(&mut step, next),
            HostedStep::Outside(reason) => return HostedStep::Outside(reason),
        }
    }
    HostedStep::Completed(step)
}

fn write_outside_reply(out: &mut Vec<u8>, reason: &str) {
    out.extend_from_slice(b"outside ");
    write_ascii_reason(out, reason);
    out.push(b'\n');
}

fn merge_step_outcome(dst: &mut StepOutcome, src: StepOutcome) {
    dst.replies.extend(src.replies);
    dst.differences.extend(src.differences);
    dst.pane_writes.extend(src.pane_writes);
    dst.client_bytes.extend(src.client_bytes);
    dst.client_actions.extend(src.client_actions);
    dst.clipboard.extend(src.clipboard);
    dst.server_stopped |= src.server_stopped;
}

fn append_difference_log(
    path: &std::ffi::OsStr,
    cwd: Option<&[u8]>,
    home: Option<&[u8]>,
    raw_line: &str,
    differences: &[Difference],
) -> io::Result<()> {
    let mut record = String::with_capacity(raw_line.len() + 128);
    record.push_str("{\"cwd\":");
    push_optional_json_hex(&mut record, cwd);
    record.push_str(",\"home\":");
    push_optional_json_hex(&mut record, home);
    record.push_str(",\"request\":");
    push_json_string(&mut record, raw_line);
    record.push_str(",\"quirks\":[");
    for (index, difference) in differences.iter().enumerate() {
        if index > 0 {
            record.push(',');
        }
        push_json_string(&mut record, difference.quirk_id());
    }
    record.push_str("]}\n");

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(record.as_bytes())?;
    file.flush()
}

fn push_optional_json_hex(out: &mut String, value: Option<&[u8]>) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let Some(bytes) = value else {
        out.push_str("null");
        return;
    };
    out.push('"');
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out.push('"');
}

fn push_json_string(out: &mut String, text: &str) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u00");
                out.push(char::from(DIGITS[c as usize >> 4]));
                out.push(char::from(DIGITS[c as usize & 0x0f]));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn is_decimal_nat(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_decimal_u32(token: &str) -> Option<u32> {
    if !is_decimal_nat(token) {
        return None;
    }
    token.parse::<u32>().ok()
}

fn decode_optional_u32(token: &str) -> Result<Option<u32>, ()> {
    if token == "-" {
        Ok(None)
    } else {
        parse_decimal_u32(token).map(Some).ok_or(())
    }
}

fn is_optional_nat(token: &str) -> bool {
    token == "-" || is_decimal_nat(token)
}

fn decode_client(token: &str) -> Option<CallerId> {
    if token == "-" {
        return Some(CallerId::Cli);
    }
    parse_decimal_u32(token).map(CallerId::Client)
}

fn decode_editor(token: &str) -> Result<Option<Vec<u8>>, ()> {
    if token == "none" {
        Ok(None)
    } else {
        decode_hex(token).map(Some).ok_or(())
    }
}

fn decode_optional_hex(token: &str) -> Result<Option<Vec<u8>>, ()> {
    if token == "-" {
        Ok(None)
    } else {
        decode_hex(token).map(Some).ok_or(())
    }
}

fn decode_hex_list(tokens: &[&str]) -> Option<Vec<Vec<u8>>> {
    tokens.iter().map(|token| decode_hex(token)).collect()
}

fn is_valid_hex(token: &str) -> bool {
    if token == "-" {
        return true;
    }
    let bytes = token.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    remainder.is_empty()
        && pairs
            .iter()
            .all(|&[high, low]| hex_value(high).is_some() && hex_value(low).is_some())
}

fn decode_hex(token: &str) -> Option<Vec<u8>> {
    if token == "-" {
        return Some(Vec::new());
    }
    let bytes = token.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for &[high, low] in pairs {
        let hi = hex_value(high)?;
        let lo = hex_value(low)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn write_hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        out.push(b'-');
        return;
    }
    out.reserve(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)]);
        out.push(DIGITS[usize::from(byte & 0x0f)]);
    }
}

fn mentions_bytes(arguments: Option<&[Vec<u8>]>, text: Option<&[u8]>, needle: &[u8]) -> bool {
    match (arguments, text) {
        (Some(args), _) => args
            .iter()
            .any(|arg| arg.windows(needle.len()).any(|w| w == needle)),
        (None, Some(raw)) => raw.windows(needle.len()).any(|w| w == needle),
        _ => false,
    }
}

fn mentions_format_job_expand(arguments: Option<&[Vec<u8>]>, text: Option<&[u8]>) -> bool {
    mentions_bytes(arguments, text, b"#(")
        || mentions_bytes(arguments, text, b"#{T:")
        || mentions_bytes(arguments, text, b"#{E:")
}

fn is_list_buffers_command(arguments: Option<&[Vec<u8>]>, text: Option<&[u8]>) -> bool {
    match (arguments, text) {
        (Some(args), _) => matches!(
            args.first().map(Vec::as_slice),
            Some(b"list-buffers" | b"lsb")
        ),
        (None, Some(raw)) => {
            let trimmed = raw.trim_ascii_start();
            trimmed.starts_with(b"list-buffers") || trimmed.starts_with(b"lsb")
        }
        _ => false,
    }
}

fn default_list_panes_history_output(
    step: &StepOutcome,
    arguments: Option<&[Vec<u8>]>,
    text: Option<&[u8]>,
) -> bool {
    let is_default_list_panes = match (arguments, text) {
        (Some(args), _) => {
            let Some(name) = args.first().map(Vec::as_slice) else {
                return false;
            };
            let is_cmd = name == b"list-panes" || name == b"lsp";
            let has_fmt = args[1..]
                .iter()
                .any(|arg| arg.starts_with(b"-") && arg[1..].contains(&b'F'));
            is_cmd && !has_fmt
        }
        (None, Some(raw)) => {
            let trimmed = raw.trim_ascii_start();
            let is_cmd = trimmed.starts_with(b"list-panes") || trimmed.starts_with(b"lsp");
            is_cmd && !trimmed.windows(2).any(|w| w == b"-F")
        }
        _ => false,
    };
    if !is_default_list_panes {
        return false;
    }
    step.replies.iter().any(|reply| {
        matches!(
            &reply.kind,
            ReplyKind::Ok { lines }
                if lines.iter().any(|line| {
                    line.windows(10).any(|w| w == b" [history ")
                        && line.windows(9).any(|w| w == b" bytes] %")
                })
        )
    })
}

fn write_ascii_reason(out: &mut Vec<u8>, reason: &str) {
    for byte in reason.bytes() {
        if (0x20..=0x7e).contains(&byte) {
            out.push(byte);
        } else {
            out.push(b'?');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_context_bounds_total_bytes_and_distinct_files() {
        let mut context = StoredContext::default();
        let big = vec![b'a'; 8 * 1024 * 1024 - 16];
        assert!(context.track_file(b"f1", big.len()));
        assert!(context.track_file(b"f2", big.len()));
        assert!(!context.track_file(b"f3", 64));
        assert!(context.track_file(b"f2", 16));
        assert!(context.set_caller(
            CallerId::Cli,
            CallerPaths {
                directory: Some(big),
                home: None,
            }
        ));
        assert!(!context.set_caller_env(
            CallerId::Cli,
            &[b"A=".iter().chain(&vec![b'e'; 64]).copied().collect()]
        ));
        assert!(context.set_caller_env(CallerId::Cli, &[b"A=1234567".to_vec()]));
        assert_eq!(
            context.stored_bytes,
            (8 * 1024 * 1024 - 16) * 2 + 2 + 18 + 8
        );

        let mut many_files = StoredContext::default();
        for index in 0..STORED_FILES_MAX {
            let key = format!("p{index}").into_bytes();
            assert!(many_files.track_file(&key, 0));
        }
        assert!(!many_files.track_file(b"extra", 0));
        assert!(many_files.track_file(b"p0", 7));
    }

    #[test]
    fn bounded_line_reader_discards_overlong_lines_and_keeps_going() {
        let mut input = vec![b'x'; 32];
        input.push(b'\n');
        input.extend_from_slice(b"notes on\n");
        let mut cursor = io::Cursor::new(input);
        let mut buf = Vec::new();
        assert!(matches!(
            read_bounded_line(&mut cursor, &mut buf, 16).unwrap(),
            LineRead::TooLong
        ));
        assert!(buf.is_empty());
        assert!(matches!(
            read_bounded_line(&mut cursor, &mut buf, 16).unwrap(),
            LineRead::Line
        ));
        assert_eq!(buf, b"notes on\n");
        assert!(matches!(
            read_bounded_line(&mut cursor, &mut buf, 16).unwrap(),
            LineRead::Eof
        ));
    }

    #[test]
    fn step_reply_renders_sent_note_and_raw_trailers() {
        let step = StepOutcome {
            replies: vec![multiplexer_engine::Reply {
                command: None,
                kind: ReplyKind::OkRaw {
                    data: b"abc".to_vec(),
                },
            }],
            differences: Vec::new(),
            pane_writes: vec![multiplexer_sim::PaneWrite {
                pane: PaneId::new(2),
                data: b"xy".to_vec(),
            }],
            client_bytes: vec![
                multiplexer_sim::ClientMessage {
                    client: ClientId::new(1),
                    kind: ClientBytesKind::Control,
                    data: b"%begin".to_vec(),
                },
                multiplexer_sim::ClientMessage {
                    client: ClientId::new(1),
                    kind: ClientBytesKind::Reply,
                    data: b"ignored".to_vec(),
                },
            ],
            client_actions: Vec::new(),
            clipboard: Vec::new(),
            server_stopped: false,
        };
        let mut out = Vec::new();
        let routing = ReplyRouting {
            submissions: &VecDeque::new(),
            caller: None,
        };
        write_step_reply(
            &step,
            true,
            &[ClientId::new(0), ClientId::new(1)],
            &routing,
            &mut out,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "ok 1\n616263\nsent 2 7879\nnote 1 25626567696e\nstdout-raw\n.\n"
        );
    }

    #[test]
    fn output_of_a_woken_waiter_goes_into_its_own_block() {
        let mut driver = Driver::new(None);
        let mut out = Vec::new();
        let mut send = |driver: &mut Driver, line: String| {
            driver.handle_line(&line, &mut out).unwrap();
            String::from_utf8(out.clone()).unwrap()
        };
        let words = |words: &[&str]| -> String {
            words
                .iter()
                .map(|word| hex_str(word.as_bytes()))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            send(&mut driver, format!("reset {} none", hex_str(b"/bin/sh"))),
            "ok\n"
        );
        let new_session = words(&["new-session", "-d", "-s", "main", "cat", "-"]);
        assert_eq!(
            send(&mut driver, format!("run - {new_session}")),
            "ok 0\n.\n"
        );
        assert_eq!(
            send(&mut driver, format!("client {} -", hex_str(b"waiter"))),
            "ok 0\n"
        );
        let attach = words(&["attach-session", "-t", "main"]);
        assert_eq!(send(&mut driver, format!("run 0 {attach}")), "ok 0\n.\n");
        assert_eq!(send(&mut driver, "notes on".to_owned()), "ok\n");
        let wait = hex_str(b"wait-for x ; display-message -p after");
        let waited = send(&mut driver, format!("text 0 {wait}"));
        assert_eq!(waited.lines().next(), Some("ok 0"));
        let signal = words(&["wait-for", "-S", "x"]);
        let woken = send(&mut driver, format!("run - {signal}"));
        let notes: Vec<String> = woken
            .lines()
            .filter_map(|line| line.strip_prefix("note 0 "))
            .map(|hex| String::from_utf8(decode_hex(hex).unwrap()).unwrap())
            .map(|line| line.split(' ').next().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(woken.lines().next(), Some("ok 0"));
        assert_eq!(notes, ["%begin", "after", "%end"]);
    }

    #[test]
    fn real_job_times_out_and_answers_outside() {
        let mut driver = Driver::new_with_timeout(None, Duration::from_millis(120));
        let mut out = Vec::new();
        let reset = format!("reset {} none", hex_str(b"/bin/sh"));
        driver.handle_line(&reset, &mut out).unwrap();
        assert_eq!(out, b"ok\n");
        let run_sleep = format!("run - {} {}", hex_str(b"run-shell"), hex_str(b"sleep 5"));
        driver.handle_line(&run_sleep, &mut out).unwrap();
        assert_eq!(out, b"outside shell job timed out\n");
    }

    #[test]
    fn pane_whose_program_is_missing_answers_outside() {
        let mut driver = Driver::new(None);
        let mut send = |line: String| {
            let mut out = Vec::new();
            driver.handle_line(&line, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let run = |argv: &[&str]| {
            let words: Vec<String> = argv.iter().map(|arg| hex_str(arg.as_bytes())).collect();
            format!("run - {}", words.join(" "))
        };
        assert_eq!(send(format!("reset {} none", hex_str(b"/bin/sh"))), "ok\n");
        assert_eq!(
            send(run(&["new-session", "-d", "-s", "s", "cat", "-"])),
            "ok 0\n.\n"
        );
        let missing = ["new-window", "-d", "-t", "s:", "bg=blue", "-T", "x"];
        assert_eq!(send(run(&missing)), "outside pane program not found\n");
        let lasting = ["split-window", "-d", "-t", "s:0", "sh", "-c", "exec cat"];
        assert_eq!(send(run(&lasting)), "ok 0\n.\n");
    }

    #[test]
    fn pushes_working_directory_fact_for_started_panes() {
        use std::os::unix::ffi::OsStrExt;

        let base = env::temp_dir().join(format!(
            "libmultiplexer-driver-pane-cwd-{}",
            std::process::id()
        ));
        let work = base.join("work");
        let sub = work.join("sub");
        let home = base.join("home");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let work_real = std::fs::canonicalize(&work).unwrap();
        let sub_real = std::fs::canonicalize(&sub).unwrap();
        let home_real = std::fs::canonicalize(&home).unwrap();

        let mut driver = Driver::new(None);
        let mut out = Vec::new();
        driver
            .handle_line(&format!("reset {} none", hex_str(b"/bin/sh")), &mut out)
            .unwrap();
        assert_eq!(out, b"ok\n");
        driver
            .handle_line(
                &format!(
                    "caller - {} {}",
                    hex_str(work.as_os_str().as_bytes()),
                    hex_str(home.as_os_str().as_bytes())
                ),
                &mut out,
            )
            .unwrap();
        assert_eq!(out, b"ok\n");
        for argv in [
            vec![b"new-session".as_slice(), b"-ds", b"alpha", b"cat", b"-"],
            vec![
                b"new-window".as_slice(),
                b"-dt",
                b"alpha:1",
                b"-c",
                b"/nonexistent-driver-pane-cwd",
                b"cat",
                b"-",
            ],
            vec![
                b"split-window".as_slice(),
                b"-dt",
                b"alpha:0.0",
                b"-c",
                sub.as_os_str().as_bytes(),
                b"cat",
                b"-",
            ],
        ] {
            let mut line = String::from("run -");
            for arg in argv {
                line.push(' ');
                line.push_str(&hex_str(arg));
            }
            driver.handle_line(&line, &mut out).unwrap();
            assert_eq!(out, b"ok 0\n.\n");
        }

        let query = format!(
            "run - {} {} {} {} {}",
            hex_str(b"display-message"),
            hex_str(b"-p"),
            hex_str(b"-t"),
            hex_str(b"alpha:0.0"),
            hex_str(b"#{W:#{P:#{pane_id}=#{pane_current_path};}}")
        );
        driver.handle_line(&query, &mut out).unwrap();
        let expected_value = format!(
            "%0={};%2={};%1={};",
            work_real.display(),
            sub_real.display(),
            home_real.display(),
        );
        let expected = format!("ok 1\n{}\n.\n", hex_str(expected_value.as_bytes()));
        assert_eq!(String::from_utf8(out).unwrap(), expected);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn hex_str(bytes: &[u8]) -> String {
        let mut buf = Vec::new();
        write_hex(&mut buf, bytes);
        String::from_utf8(buf).unwrap()
    }
}
