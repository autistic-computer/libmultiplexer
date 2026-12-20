use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use multiplexer_engine::{
    AccountKind, CaptureContent, CaptureLineBound, CaptureLineFlags, CaptureLineNumbers,
    CaptureLineTime, CaptureScreen, CaptureSequences, CaptureTrailingSpaces, Engine,
    ExecutableCheck, FileWriteMode, FormatTarget, JobStderr, PaneCaptureSource, PaneFactQuery,
    PaneFactQueryKind, PaneSearchCase, PaneSearchMatch, PaneStartMode, PipeDirection, Request,
    RequestKind,
};
use multiplexer_lang::{
    Command, CommandKind, CommandValue, ParseContext, ParseEnv, parse_arguments, parse_string,
};
use multiplexer_sim::{
    HostReply, OwnedPaneCaptureResult, OwnedPaneFactAnswer, OwnedPaneFactValue,
    OwnedResolvedAccount, RequestHost, ScriptedJob, glob_virtual_files, read_virtual_file,
};
use multiplexer_state::environment::Visibility;
use multiplexer_state::{PaneFlags, PaneId};
use multiplexer_text::push_display;

pub(crate) const JOB_TIMEOUT_MS: u64 = 5_000;
const JOB_OUTPUT_BYTES_MAX: usize = 4 * 1024 * 1024;
const JOB_POLL_INTERVAL_MS: u64 = 2;
const FILE_READ_BYTES_MAX: usize = 16 * 1024 * 1024;
const GLOB_RESULTS_MAX: usize = 4_096;
const GLOB_DEPTH_MAX: usize = 256;
const GLOB_WORK_MAX: usize = 65_536;
const COMMAND_INSPECT_DEPTH_MAX: usize = 16;
const COMMAND_INSPECT_NODES_MAX: usize = 4_096;
const SHELL_PATH: &str = "/bin/sh";
const SHELL_ARGV0: &str = "sh";
const DEFAULT_PATH: &[u8] = b"/usr/local/bin:/usr/bin:/bin";

enum ReadOutcome {
    Bytes(Vec<u8>),
    Overflow,
    Error(io::Error),
}

enum GlobFsError {
    Failed(&'static [u8]),
    Outside(&'static str),
}

struct RealGlobFrame {
    part_index: usize,
    actual: PathBuf,
    printed: Vec<u8>,
}

static TMUX_STUB_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TmuxStubDir {
    dir: PathBuf,
    marker: PathBuf,
}

impl TmuxStubDir {
    fn create() -> io::Result<Self> {
        let pid = std::process::id();
        let seq = TMUX_STUB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("mux-driver-tmux-{pid}-{seq}"));
        fs::create_dir_all(&dir)?;
        let marker = dir.join("invoked");
        let stub = dir.join("tmux");
        let mut script = Vec::new();
        script.extend_from_slice(b"#!/bin/sh\n: > '");
        for &byte in marker.as_os_str().as_bytes() {
            if byte == b'\'' {
                script.extend_from_slice(b"'\\''");
            } else {
                script.push(byte);
            }
        }
        script.extend_from_slice(b"'\nexit 127\n");
        let mut file = File::create(&stub)?;
        file.write_all(&script)?;
        drop(file);
        fs::set_permissions(&stub, Permissions::from_mode(0o700))?;
        Ok(Self { dir, marker })
    }

    fn clear_marker(&self) {
        let _ = fs::remove_file(&self.marker);
    }

    fn take_invoked(&self) -> bool {
        if self.marker.exists() {
            let _ = fs::remove_file(&self.marker);
            true
        } else {
            false
        }
    }
}

impl Drop for TmuxStubDir {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.marker);
        let _ = fs::remove_file(self.dir.join("tmux"));
        let _ = fs::remove_dir(&self.dir);
    }
}

pub(crate) struct RealHost {
    job_timeout: Duration,
    startup_shell: Vec<u8>,
    startup_editor: Option<Vec<u8>>,
    cli_directory: Option<Vec<u8>>,
    cli_home: Option<Vec<u8>>,
    cli_environment: Vec<(Vec<u8>, Vec<u8>)>,
    virtual_files: BTreeMap<Vec<u8>, Vec<u8>>,
    scripted_jobs: BTreeMap<Vec<u8>, ScriptedJob>,
    untouched_empty_panes: BTreeSet<u32>,
    touched_panes: BTreeSet<u32>,
    unknown_history_gen_panes: BTreeSet<u32>,
    tmux_stub: Option<TmuxStubDir>,
    has_format_job: bool,
}

impl RealHost {
    pub(crate) fn new(job_timeout: Duration) -> Self {
        Self {
            job_timeout,
            startup_shell: Vec::new(),
            startup_editor: None,
            cli_directory: None,
            cli_home: None,
            cli_environment: Vec::new(),
            virtual_files: BTreeMap::new(),
            scripted_jobs: BTreeMap::new(),
            untouched_empty_panes: BTreeSet::new(),
            touched_panes: BTreeSet::new(),
            unknown_history_gen_panes: BTreeSet::new(),
            tmux_stub: None,
            has_format_job: false,
        }
    }

    pub(crate) fn reset(&mut self, shell: Vec<u8>, editor: Option<Vec<u8>>) {
        self.startup_shell = shell;
        self.startup_editor = editor;
        self.cli_directory = None;
        self.cli_home = None;
        self.cli_environment.clear();
        self.virtual_files.clear();
        self.scripted_jobs.clear();
        self.untouched_empty_panes.clear();
        self.touched_panes.clear();
        self.unknown_history_gen_panes.clear();
        self.has_format_job = false;
    }

    pub(crate) fn set_has_format_job(&mut self, value: bool) {
        self.has_format_job = value;
    }

    pub(crate) fn record_started_pane(
        &mut self,
        pane: PaneId,
        mode: PaneStartMode,
        arguments: &[Vec<u8>],
    ) {
        if is_silent_started_pane(mode, arguments) {
            self.touched_panes.remove(&pane.raw());
            self.untouched_empty_panes.insert(pane.raw());
        } else {
            self.untouched_empty_panes.remove(&pane.raw());
            self.touched_panes.insert(pane.raw());
        }
    }

    pub(crate) fn mark_pane_touched(&mut self, pane: PaneId) {
        self.untouched_empty_panes.remove(&pane.raw());
        self.touched_panes.insert(pane.raw());
        self.unknown_history_gen_panes.insert(pane.raw());
    }

    pub(crate) fn has_live_touched_pane(&self, engine: &Engine) -> bool {
        let mut panes = Vec::new();
        engine.state().collect_pane_windows(&mut panes);
        panes
            .iter()
            .any(|&(pane, _)| !self.is_untouched_empty(engine, pane))
    }

    pub(crate) fn has_live_unknown_history_gen_pane(&self, engine: &Engine) -> bool {
        let mut panes = Vec::new();
        engine.state().collect_pane_windows(&mut panes);
        panes.iter().any(|&(pane, _)| {
            self.unknown_history_gen_panes.contains(&pane.raw())
                || !self.is_untouched_empty(engine, pane)
        })
    }

    fn is_untouched_empty(&self, engine: &Engine, pane: PaneId) -> bool {
        let Some(detail) = engine.state().pane_detail(pane) else {
            return false;
        };
        if self.touched_panes.contains(&pane.raw()) {
            return false;
        }
        let mut dead_buf = Vec::new();
        let target = FormatTarget {
            pane: Some(pane),
            ..FormatTarget::empty()
        };
        if engine
            .expand_format_into(0, b"#{pane_dead}", target, &mut dead_buf)
            .is_err()
            || dead_buf != b"0"
        {
            return false;
        }
        detail.flags.contains(PaneFlags::EMPTY)
            || detail.pid == 0
            || self.untouched_empty_panes.contains(&pane.raw())
    }

    pub(crate) fn set_cli_paths(&mut self, directory: Option<Vec<u8>>, home: Option<Vec<u8>>) {
        self.cli_directory = directory;
        self.cli_home = home;
    }

    pub(crate) fn set_cli_environment(&mut self, environment: Vec<(Vec<u8>, Vec<u8>)>) {
        self.cli_environment = environment;
    }

    pub(crate) fn set_virtual_file(&mut self, path: Vec<u8>, contents: Vec<u8>) {
        self.virtual_files.insert(path, contents);
    }

    pub(crate) fn set_scripted_job(&mut self, command: Vec<u8>, status: i32, output: Vec<u8>) {
        self.scripted_jobs
            .insert(command, ScriptedJob { status, output });
    }

    pub(crate) fn job_timeout_ms(&self) -> u64 {
        u64::try_from(self.job_timeout.as_millis()).unwrap_or(u64::MAX)
    }

    pub(crate) fn resolve_pane_cwd(&self, requested: Option<&[u8]>) -> Vec<u8> {
        if let Some(raw) = requested {
            let candidate = self.normalize_cwd(c_string_prefix(raw));
            if let Some(real) = canonical_real_dir(&candidate) {
                return real;
            }
        } else if let Some(dir) = self.cli_directory.as_deref() {
            let candidate = c_string_prefix(dir);
            if let Some(real) = canonical_real_dir(candidate) {
                return real;
            }
        }
        if let Some(home) = self.resolve_home() {
            let candidate = c_string_prefix(home);
            if let Some(real) = canonical_real_dir(candidate) {
                return real;
            }
        }
        b"/".to_vec()
    }

    fn ensure_tmux_stub(&mut self) -> Option<&TmuxStubDir> {
        if self.tmux_stub.is_none() {
            self.tmux_stub = TmuxStubDir::create().ok();
        }
        self.tmux_stub.as_ref()
    }

    fn run_job(
        &mut self,
        engine: &Engine,
        command: &[u8],
        directory: Option<&[u8]>,
        environment: &[(Vec<u8>, Vec<u8>)],
        stderr: JobStderr,
    ) -> HostReply {
        if let Some(scripted) = self.scripted_jobs.get(command) {
            return HostReply::JobFinished {
                status: scripted.status,
                output: scripted.output.clone(),
            };
        }
        let cmd_bytes = c_string_prefix(command);
        let cwd = self.resolve_job_cwd(directory);
        let mut env_map = self.build_job_env(engine, environment, &cwd);
        let stub_dir = self.ensure_tmux_stub().map(|stub| {
            stub.clear_marker();
            stub.dir.as_os_str().as_bytes().to_vec()
        });
        if let Some(dir_bytes) = stub_dir {
            let mut new_path = dir_bytes;
            if let Some(existing) = env_map.get(b"PATH".as_slice())
                && !existing.is_empty()
            {
                new_path.push(b':');
                new_path.extend_from_slice(existing);
            }
            env_map.insert(b"PATH".to_vec(), new_path);
        }

        let (reader, writer) = match io::pipe() {
            Ok(pair) => pair,
            Err(error) => {
                return HostReply::Failed {
                    reason: os_error_bytes(&error),
                };
            }
        };
        let stderr_stdio = match stderr {
            JobStderr::Discard => Stdio::null(),
            JobStderr::Capture => match writer.try_clone() {
                Ok(err_writer) => Stdio::from(err_writer),
                Err(error) => {
                    return HostReply::Failed {
                        reason: os_error_bytes(&error),
                    };
                }
            },
        };

        let mut proc_cmd = ProcessCommand::new(SHELL_PATH);
        proc_cmd
            .arg0(SHELL_ARGV0)
            .arg("-c")
            .arg(OsStr::from_bytes(cmd_bytes))
            .current_dir(Path::new(OsStr::from_bytes(&cwd)))
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::from(writer))
            .stderr(stderr_stdio);
        for (key, value) in &env_map {
            proc_cmd.env(OsStr::from_bytes(key), OsStr::from_bytes(value));
        }

        let spawn_result = proc_cmd.spawn();
        drop(proc_cmd);
        let mut child = match spawn_result {
            Ok(child) => child,
            Err(error) => {
                return HostReply::Failed {
                    reason: os_error_bytes(&error),
                };
            }
        };

        let (tx, rx) = mpsc::channel();
        let _reader = thread::spawn(move || {
            let outcome = read_bounded_stream(reader, JOB_OUTPUT_BYTES_MAX);
            let _ = tx.send(outcome);
        });

        let reply = wait_child_with_timeout(&mut child, &rx, self.job_timeout);
        if self
            .tmux_stub
            .as_ref()
            .is_some_and(TmuxStubDir::take_invoked)
        {
            return HostReply::Outside("shell job invoked tmux".to_owned());
        }
        reply
    }

    fn resolve_job_cwd(&self, requested: Option<&[u8]>) -> Vec<u8> {
        if let Some(raw) = requested {
            let candidate = self.normalize_cwd(c_string_prefix(raw));
            if !candidate.is_empty() && is_real_dir(&candidate) {
                return candidate;
            }
        } else if let Some(dir) = self.cli_directory.as_deref() {
            let candidate = c_string_prefix(dir);
            if !candidate.is_empty() && is_real_dir(candidate) {
                return candidate.to_vec();
            }
        }
        if let Some(home) = self.resolve_home() {
            let candidate = c_string_prefix(home);
            if !candidate.is_empty() && is_real_dir(candidate) {
                return candidate.to_vec();
            }
        }
        b"/".to_vec()
    }

    fn normalize_cwd(&self, raw: &[u8]) -> Vec<u8> {
        if raw.starts_with(b"/") {
            return raw.to_vec();
        }
        if let Some(base) = self.cli_directory.as_deref() {
            let base_clean = c_string_prefix(base);
            if !base_clean.is_empty() {
                let mut joined = Vec::with_capacity(base_clean.len() + 1 + raw.len());
                joined.extend_from_slice(base_clean);
                joined.push(b'/');
                joined.extend_from_slice(raw);
                return joined;
            }
        }
        raw.to_vec()
    }

    fn resolve_home(&self) -> Option<&[u8]> {
        if let Some(home) = self.cli_home.as_deref() {
            return Some(home);
        }
        self.cli_environment
            .iter()
            .find(|(k, _)| k.as_slice() == b"HOME")
            .map(|(_, v)| v.as_slice())
    }

    fn build_job_env(
        &self,
        engine: &Engine,
        request_env: &[(Vec<u8>, Vec<u8>)],
        cwd: &[u8],
    ) -> BTreeMap<Vec<u8>, Vec<u8>> {
        let mut map = BTreeMap::new();
        if self.cli_environment.is_empty() {
            let path_bytes = env::var_os("PATH")
                .map_or_else(|| DEFAULT_PATH.to_vec(), |val| val.as_bytes().to_vec());
            map.insert(b"PATH".to_vec(), path_bytes);
            map.insert(b"LANG".to_vec(), b"C.UTF-8".to_vec());
            map.insert(b"LC_ALL".to_vec(), b"C.UTF-8".to_vec());
            if let Some(home) = self.cli_home.as_deref() {
                insert_env_pair(&mut map, b"HOME", home);
            }
            if !self.startup_shell.is_empty() {
                insert_env_pair(&mut map, b"SHELL", &self.startup_shell);
            }
            if let Some(editor) = self.startup_editor.as_deref() {
                insert_env_pair(&mut map, b"EDITOR", editor);
            }
        } else {
            for (key, value) in &self.cli_environment {
                insert_env_pair(&mut map, key, value);
            }
        }
        map.remove(b"TMUX".as_slice());
        map.remove(b"TMUX_PANE".as_slice());

        for entry in engine.environment().global().iter() {
            if entry.visibility == Visibility::Hidden || entry.value.is_none() {
                map.remove(c_string_prefix(entry.name));
            }
        }
        for (key, value) in request_env {
            insert_env_pair(&mut map, key, value);
        }
        insert_env_pair(&mut map, b"PWD", cwd);
        map
    }

    fn read_file(&self, raw_path: &[u8]) -> HostReply {
        let path = c_string_prefix(raw_path);
        if path == b"-" {
            if let Some(contents) = self.virtual_files.get(b"-".as_slice()) {
                return HostReply::FileRead {
                    contents: contents.clone(),
                };
            }
            return HostReply::FileRead {
                contents: Vec::new(),
            };
        }
        let file = match File::open(Path::new(OsStr::from_bytes(path))) {
            Ok(file) => file,
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound
                    && let Ok(contents) = read_virtual_file(&self.virtual_files, path)
                {
                    return HostReply::FileRead { contents };
                }
                return HostReply::Failed {
                    reason: os_error_bytes(&error),
                };
            }
        };
        match read_bounded_stream(file, FILE_READ_BYTES_MAX) {
            ReadOutcome::Bytes(contents) => HostReply::FileRead { contents },
            ReadOutcome::Overflow => HostReply::Outside("file read exceeded size limit".to_owned()),
            ReadOutcome::Error(error) => HostReply::Failed {
                reason: os_error_bytes(&error),
            },
        }
    }

    fn write_file(&mut self, raw_path: &[u8], data: &[u8], mode: FileWriteMode) -> HostReply {
        let path = c_string_prefix(raw_path);
        let mut options = OpenOptions::new();
        options.write(true).create(true);
        match mode {
            FileWriteMode::Truncate => {
                options.truncate(true);
            }
            FileWriteMode::Append => {
                options.append(true);
            }
        }
        let mut file = match options.open(Path::new(OsStr::from_bytes(path))) {
            Ok(file) => file,
            Err(error) => {
                return HostReply::Failed {
                    reason: os_error_bytes(&error),
                };
            }
        };
        if let Err(error) = file.write_all(data) {
            return HostReply::Failed {
                reason: os_error_bytes(&error),
            };
        }
        self.virtual_files.remove(path);
        HostReply::FileWritten
    }

    fn glob_paths(&self, raw_pattern: &[u8]) -> HostReply {
        let pattern = c_string_prefix(raw_pattern);
        let mut paths = match glob_real_fs(pattern) {
            Ok(paths) => paths,
            Err(GlobFsError::Outside(reason)) => return HostReply::Outside(reason.to_owned()),
            Err(GlobFsError::Failed(reason)) => {
                return HostReply::Failed {
                    reason: reason.to_vec(),
                };
            }
        };
        if !self.virtual_files.is_empty() {
            match glob_virtual_files(&self.virtual_files, pattern) {
                Ok(virtual_paths) => paths.extend(virtual_paths),
                Err(b"source-file glob character class locale unavailable") => {
                    return HostReply::Outside(
                        "source-file glob character class locale unavailable".to_owned(),
                    );
                }
                Err(reason) => {
                    return HostReply::Failed {
                        reason: reason.to_vec(),
                    };
                }
            }
        }
        paths.sort();
        paths.dedup();
        HostReply::GlobMatched { paths }
    }

    fn capture_pane(&self, engine: &Engine, pane: PaneId, source: PaneCaptureSource) -> HostReply {
        if !self.is_untouched_empty(engine, pane) {
            return HostReply::Outside("capture-pane needs pane screen".to_owned());
        }
        match source {
            PaneCaptureSource::Grid => {
                HostReply::Outside("capture-pane -R needs pane grid".to_owned())
            }
            PaneCaptureSource::Pending { .. } => HostReply::PaneCaptured {
                result: OwnedPaneCaptureResult::Bytes(Vec::new()),
            },
            PaneCaptureSource::History {
                screen: CaptureScreen::Alternate,
                ..
            } => HostReply::PaneCaptured {
                result: OwnedPaneCaptureResult::NoAlternateScreen,
            },
            PaneCaptureSource::History {
                screen: CaptureScreen::Mode,
                ..
            } => HostReply::Outside("capture-pane -M needs mode screen".to_owned()),
            PaneCaptureSource::History {
                screen: CaptureScreen::Main,
                content,
                start,
                end,
                sequences,
                escape: _,
                line_numbers,
                line_flags,
                line_time,
                wrapped_lines: _,
                empty_cells: _,
                trailing_spaces,
            } => {
                if content == CaptureContent::Hyperlinks {
                    return HostReply::PaneCaptured {
                        result: OwnedPaneCaptureResult::Bytes(Vec::new()),
                    };
                }
                if sequences == CaptureSequences::Include
                    || line_time == CaptureLineTime::Include
                    || trailing_spaces == CaptureTrailingSpaces::Preserve
                {
                    return HostReply::Outside("capture-pane needs pane screen".to_owned());
                }
                let Some(pane_view) = engine.state().pane(pane) else {
                    return HostReply::Outside("capture-pane target pane missing".to_owned());
                };
                if pane_view.rect.height == 0 {
                    return HostReply::Outside("capture-pane pane height is zero".to_owned());
                }
                let max_row = pane_view.rect.height - 1;
                let mut top = resolve_empty_capture_bound(start, max_row);
                let mut bottom = resolve_empty_capture_bound(end, max_row);
                if bottom < top {
                    std::mem::swap(&mut top, &mut bottom);
                }
                let mut out = Vec::new();
                for row in top..=bottom {
                    if line_numbers == CaptureLineNumbers::Include {
                        push_display(&mut out, row);
                        out.push(b' ');
                    }
                    if line_flags == CaptureLineFlags::Include {
                        out.extend_from_slice(b"- ");
                    }
                    out.push(b'\n');
                }
                HostReply::PaneCaptured {
                    result: OwnedPaneCaptureResult::Bytes(out),
                }
            }
        }
    }

    fn query_pane_facts(&self, engine: &Engine, queries: &[PaneFactQuery]) -> HostReply {
        let mut answers = Vec::with_capacity(queries.len());
        for query in queries {
            match &query.kind {
                PaneFactQueryKind::PaneSearch {
                    pattern,
                    matching,
                    case,
                } => {
                    if !self.is_untouched_empty(engine, query.pane) {
                        return HostReply::Outside("pane search needs pane screen".to_owned());
                    }
                    match pane_search_empty(engine, query.pane, pattern, *matching, *case) {
                        Ok(matched_row) => answers.push(OwnedPaneFactAnswer {
                            query: query.clone(),
                            value: OwnedPaneFactValue::Search { matched_row },
                        }),
                        Err(reason) => return HostReply::Outside(reason.to_owned()),
                    }
                }
                PaneFactQueryKind::HistoryAllBytes
                | PaneFactQueryKind::MouseWord { .. }
                | PaneFactQueryKind::MouseLine { .. }
                | PaneFactQueryKind::MouseHyperlink { .. } => {
                    return HostReply::Outside("pane fact needs pane screen".to_owned());
                }
            }
        }
        HostReply::PaneFacts { answers }
    }

    fn lookup_account(&self, kind: AccountKind, raw_name: &[u8]) -> HostReply {
        let name = c_string_prefix(raw_name);
        if name.is_empty() || name.contains(&b':') || name.contains(&b'\n') {
            return HostReply::AccountResolved { account: None };
        }
        let account = resolve_system_account(kind, name);
        HostReply::AccountResolved { account }
    }

    fn lookup_account_names(&self, queries: &[multiplexer_engine::AccountIdQuery]) -> HostReply {
        let names = queries
            .iter()
            .map(|query| resolve_system_account_name(query.kind, query.id))
            .collect();
        HostReply::AccountNamesResolved { names }
    }

    fn check_executable(&self, raw_path: &[u8]) -> HostReply {
        let path = c_string_prefix(raw_path);
        let executable = if !path.is_empty()
            && ProcessCommand::new(SHELL_PATH)
                .arg("-c")
                .arg("test -x \"$1\"")
                .arg("_")
                .arg(OsStr::from_bytes(path))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        {
            ExecutableCheck::Executable
        } else {
            ExecutableCheck::NotExecutable
        };
        HostReply::ExecutableChecked { executable }
    }

    fn query_terminals(&self) -> HostReply {
        HostReply::TerminalsReport { text: Vec::new() }
    }

    fn query_jobs(&self) -> HostReply {
        if self.has_format_job {
            return HostReply::Outside("show-messages -J needs live host job table".to_owned());
        }
        HostReply::JobsReport { text: Vec::new() }
    }
}

impl RequestHost for RealHost {
    fn answer(&mut self, engine: &Engine, request: &Request) -> Option<HostReply> {
        match &request.kind {
            RequestKind::RunJob {
                command,
                directory,
                environment,
                stderr,
                ..
            } => Some(self.run_job(engine, command, directory.as_deref(), environment, *stderr)),
            RequestKind::ReadFile { path } => Some(self.read_file(path)),
            RequestKind::WriteFile { path, data, mode } => Some(self.write_file(path, data, *mode)),
            RequestKind::GlobPaths { pattern } => Some(self.glob_paths(pattern)),
            RequestKind::CapturePane { pane, source } => {
                Some(self.capture_pane(engine, *pane, *source))
            }
            RequestKind::OpenPanePipe {
                pane, direction, ..
            } => {
                if matches!(direction, PipeDirection::Input | PipeDirection::InputOutput) {
                    self.mark_pane_touched(*pane);
                }
                None
            }
            RequestKind::FeedPaneInput { pane, .. } => {
                if self
                    .virtual_files
                    .get(b"-".as_slice())
                    .is_some_and(|contents| !contents.is_empty())
                {
                    self.mark_pane_touched(*pane);
                }
                Some(HostReply::PaneInputFinished)
            }
            RequestKind::QueryPaneFacts { queries } => Some(self.query_pane_facts(engine, queries)),
            RequestKind::StartPane {
                pane,
                mode,
                arguments,
                ..
            } => {
                self.record_started_pane(*pane, *mode, arguments);
                None
            }
            RequestKind::OpenPopup { .. } => Some(HostReply::Outside(
                "display-popup needs terminal".to_owned(),
            )),
            RequestKind::CreateTempFile { .. } => {
                Some(HostReply::Outside("editor needs terminal".to_owned()))
            }
            RequestKind::LookupAccount { kind, name } => Some(self.lookup_account(*kind, name)),
            RequestKind::LookupAccountNames { queries } => Some(self.lookup_account_names(queries)),
            RequestKind::QueryTerminals { .. } => Some(self.query_terminals()),
            RequestKind::QueryJobs => Some(self.query_jobs()),
            RequestKind::CheckExecutable { path } => Some(self.check_executable(path)),
            RequestKind::ClearPaneHistory { pane, .. } => {
                self.unknown_history_gen_panes.insert(pane.raw());
                Some(HostReply::PaneHistoryCleared)
            }
            RequestKind::TrimPaneHistory { .. } => Some(HostReply::PaneHistoryTrimmed),
            RequestKind::ResizePane { pane, .. } => {
                self.unknown_history_gen_panes.insert(pane.raw());
                None
            }
            RequestKind::ClosePane { pane } => {
                self.untouched_empty_panes.remove(&pane.raw());
                self.touched_panes.remove(&pane.raw());
                self.unknown_history_gen_panes.remove(&pane.raw());
                None
            }
            RequestKind::ClosePanePipe { .. }
            | RequestKind::CancelJob { .. }
            | RequestKind::CancelPaneInput { .. }
            | RequestKind::WritePane { .. }
            | RequestKind::ResetPane { .. }
            | RequestKind::PaneViewLine { .. }
            | RequestKind::ResizePopup { .. }
            | RequestKind::WritePopup { .. }
            | RequestKind::ClosePopup { .. }
            | RequestKind::RemoveFile { .. }
            | RequestKind::ClientBytes { .. }
            | RequestKind::DetachClient { .. }
            | RequestKind::SuspendClient { .. }
            | RequestKind::LockClient { .. }
            | RequestKind::ExecClient { .. }
            | RequestKind::RedrawClient { .. }
            | RequestKind::QueryClipboard { .. }
            | RequestKind::QueryTerminalColours { .. }
            | RequestKind::ReportPaneColours { .. }
            | RequestKind::ClientMessage { .. }
            | RequestKind::PromptOpened { .. }
            | RequestKind::EndClient { .. }
            | RequestKind::SetClipboard { .. }
            | RequestKind::CopyModeAction { .. }
            | RequestKind::StopServer => None,
        }
    }
}

fn resolve_system_account(kind: AccountKind, name: &[u8]) -> Option<OwnedResolvedAccount> {
    let db = match kind {
        AccountKind::User => "passwd",
        AccountKind::Group => "group",
    };
    match ProcessCommand::new("getent")
        .arg(db)
        .arg("--")
        .arg(OsStr::from_bytes(name))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) => {
            if !out.status.success() {
                return None;
            }
            return parse_colon_account_line(&out.stdout, name);
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let path = match kind {
        AccountKind::User => "/etc/passwd",
        AccountKind::Group => "/etc/group",
    };
    if let Ok(contents) = fs::read(path) {
        for line in contents.split(|&b| b == b'\n') {
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            if let Some(account) = parse_colon_account_line(line, name) {
                return Some(account);
            }
        }
    }
    if kind == AccountKind::User
        && !name.starts_with(b"-")
        && let Ok(out) = ProcessCommand::new("id")
            .arg("-u")
            .arg(OsStr::from_bytes(name))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && out.status.success()
        && let Ok(id_str) = std::str::from_utf8(out.stdout.trim_ascii())
        && let Ok(id) = id_str.parse::<u32>()
        && let Ok(name_out) = ProcessCommand::new("id")
            .arg("-un")
            .arg(OsStr::from_bytes(name))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && name_out.status.success()
        && name_out.stdout.trim_ascii_end() == name
    {
        return Some(OwnedResolvedAccount {
            id,
            name: name.to_vec(),
        });
    }
    None
}

fn parse_colon_account_line(raw: &[u8], expected_name: &[u8]) -> Option<OwnedResolvedAccount> {
    let line = raw.split(|&b| b == b'\n').next().unwrap_or(raw);
    let mut parts = line.split(|&b| b == b':');
    let entry_name = parts.next()?;
    let _pass = parts.next()?;
    let id_bytes = parts.next()?;
    if entry_name != expected_name {
        return None;
    }
    let id = std::str::from_utf8(id_bytes).ok()?.parse::<u32>().ok()?;
    Some(OwnedResolvedAccount {
        id,
        name: entry_name.to_vec(),
    })
}

fn resolve_system_account_name(kind: AccountKind, id: u32) -> Option<Vec<u8>> {
    let db = match kind {
        AccountKind::User => "passwd",
        AccountKind::Group => "group",
    };
    let id_text = id.to_string();
    match ProcessCommand::new("getent")
        .arg(db)
        .arg("--")
        .arg(&id_text)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) => {
            if !out.status.success() {
                return None;
            }
            return parse_colon_account_name_by_id(&out.stdout, id);
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let path = match kind {
        AccountKind::User => "/etc/passwd",
        AccountKind::Group => "/etc/group",
    };
    if let Ok(contents) = fs::read(path) {
        for line in contents.split(|&b| b == b'\n') {
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            if let Some(name) = parse_colon_account_name_by_id(line, id) {
                return Some(name);
            }
        }
    }
    if kind == AccountKind::User
        && let Ok(out) = ProcessCommand::new("id")
            .arg("-un")
            .arg(&id_text)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && out.status.success()
    {
        let trimmed = out.stdout.trim_ascii_end();
        if !trimmed.is_empty() {
            return Some(trimmed.to_vec());
        }
    }
    None
}

fn parse_colon_account_name_by_id(raw: &[u8], expected_id: u32) -> Option<Vec<u8>> {
    let line = raw.split(|&b| b == b'\n').next().unwrap_or(raw);
    let mut parts = line.split(|&b| b == b':');
    let entry_name = parts.next()?;
    let _pass = parts.next()?;
    let id_bytes = parts.next()?;
    let id = std::str::from_utf8(id_bytes).ok()?.parse::<u32>().ok()?;
    if id != expected_id || entry_name.is_empty() {
        return None;
    }
    Some(entry_name.to_vec())
}

fn is_cat_binary(program: &[u8]) -> bool {
    matches!(program, b"cat" | b"/bin/cat" | b"/usr/bin/cat")
}

fn is_sleep_binary(program: &[u8]) -> bool {
    matches!(program, b"sleep" | b"/bin/sleep" | b"/usr/bin/sleep")
}

fn is_positive_sleep_arg(arg: &[u8]) -> bool {
    !arg.is_empty() && arg.iter().all(u8::is_ascii_digit) && arg.iter().any(|&b| b != b'0')
}

pub(crate) fn program_is_missing(
    mode: PaneStartMode,
    arguments: &[Vec<u8>],
    environment: &[(Vec<u8>, Vec<u8>)],
) -> bool {
    if mode != PaneStartMode::Direct {
        return false;
    }
    let Some(program) = arguments.first().map(|arg| c_string_prefix(arg)) else {
        return false;
    };
    if program.is_empty() {
        return false;
    }
    if program.contains(&b'/') {
        return !is_executable_file(Path::new(OsStr::from_bytes(program)));
    }
    let search = environment
        .iter()
        .find(|(name, _)| name == b"PATH")
        .map(|(_, value)| value.clone())
        .or_else(|| env::var_os("PATH").map(|value| value.as_bytes().to_vec()))
        .unwrap_or_else(|| b"/usr/bin:/bin".to_vec());
    !search.split(|&b| b == b':').any(|dir| {
        let dir = if dir.is_empty() { b".".as_slice() } else { dir };
        is_executable_file(&Path::new(OsStr::from_bytes(dir)).join(OsStr::from_bytes(program)))
    })
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn is_silent_started_pane(mode: PaneStartMode, arguments: &[Vec<u8>]) -> bool {
    match mode {
        PaneStartMode::LoginShell => false,
        PaneStartMode::Direct => match arguments {
            [prog] => is_cat_binary(c_string_prefix(prog)),
            [prog, arg] if is_cat_binary(c_string_prefix(prog)) => c_string_prefix(arg) == b"-",
            [prog, arg] if is_sleep_binary(c_string_prefix(prog)) => {
                is_positive_sleep_arg(c_string_prefix(arg))
            }
            _ => false,
        },
        PaneStartMode::ShellCommand => {
            let [raw] = arguments else {
                return false;
            };
            let trimmed = c_string_prefix(raw).trim_ascii();
            if is_cat_binary(trimmed) {
                return true;
            }
            if let Some(rest) = trimmed.strip_suffix(b" -")
                && is_cat_binary(rest.trim_ascii_end())
            {
                return true;
            }
            if let Some(space) = trimmed.iter().position(|&b| b == b' ') {
                let prog = &trimmed[..space];
                let arg = trimmed[space + 1..].trim_ascii_start();
                if is_sleep_binary(prog) && is_positive_sleep_arg(arg) {
                    return true;
                }
            }
            false
        }
    }
}

fn resolve_empty_capture_bound(bound: CaptureLineBound, max_row: u32) -> u32 {
    match bound {
        CaptureLineBound::HistoryTop | CaptureLineBound::VisibleTop => 0,
        CaptureLineBound::VisibleBottom => max_row,
        CaptureLineBound::Line(n) => {
            if n <= 0 {
                0
            } else {
                u32::try_from(n).unwrap_or(max_row).min(max_row)
            }
        }
    }
}

fn pane_search_empty(
    engine: &Engine,
    pane: PaneId,
    pattern: &[u8],
    matching: PaneSearchMatch,
    case: PaneSearchCase,
) -> Result<Option<u32>, &'static str> {
    let Some(pane_view) = engine.state().pane(pane) else {
        return Ok(None);
    };
    let clean = c_string_prefix(pattern);
    let mut template = Vec::with_capacity(clean.len().saturating_mul(2).saturating_add(16));
    match (matching, case) {
        (PaneSearchMatch::Glob, PaneSearchCase::Sensitive) => {
            template.extend_from_slice(b"#{m:*");
        }
        (PaneSearchMatch::Glob, PaneSearchCase::Insensitive) => {
            template.extend_from_slice(b"#{m/i:*");
        }
        (PaneSearchMatch::Regex, PaneSearchCase::Sensitive) => {
            template.extend_from_slice(b"#{m/r:");
        }
        (PaneSearchMatch::Regex, PaneSearchCase::Insensitive) => {
            template.extend_from_slice(b"#{m/ri:");
        }
    }
    for &byte in clean {
        if matches!(byte, b'#' | b',' | b'}') {
            template.push(b'#');
        }
        template.push(byte);
    }
    if matching == PaneSearchMatch::Glob {
        template.push(b'*');
    }
    template.extend_from_slice(b",}");
    let mut out = Vec::new();
    match engine.expand_format_into(0, &template, FormatTarget::empty(), &mut out) {
        Ok(_) => {
            if out == b"1" && pane_view.rect.height > 0 {
                Ok(Some(0))
            } else {
                Ok(None)
            }
        }
        Err(_) => Err("pane search pattern cannot be evaluated"),
    }
}

pub(crate) fn background_job_outside_for_argv(
    arguments: &[&[u8]],
    home: Option<&[u8]>,
) -> Option<&'static str> {
    let ctx = ParseContext {
        home,
        user_homes: &[],
        aliases: &[],
        expand: None,
    };
    let mut env = ParseEnv::new();
    let outcome = parse_arguments(&ctx, &mut env, arguments);
    let Ok(commands) = outcome.result else {
        return None;
    };
    check_background_commands(&commands, home)
}

pub(crate) fn background_job_outside_for_text(
    input: &[u8],
    home: Option<&[u8]>,
) -> Option<&'static str> {
    let ctx = ParseContext {
        home,
        user_homes: &[],
        aliases: &[],
        expand: None,
    };
    let mut env = ParseEnv::new();
    let outcome = parse_string(&ctx, &mut env, input);
    let Ok(commands) = outcome.result else {
        return None;
    };
    check_background_commands(&commands, home)
}

fn check_background_commands(commands: &[Command], home: Option<&[u8]>) -> Option<&'static str> {
    let mut stack: Vec<(Command, usize)> = commands.iter().cloned().map(|cmd| (cmd, 0)).collect();
    let mut visited = 0usize;
    while let Some((cmd, depth)) = stack.pop() {
        visited = visited.saturating_add(1);
        if visited > COMMAND_INSPECT_NODES_MAX {
            break;
        }
        match cmd.kind {
            CommandKind::IfShell => {
                if has_flag(&cmd, b'b') && !has_flag(&cmd, b'F') {
                    return Some("background if-shell job timing is nondeterministic");
                }
                if depth < COMMAND_INSPECT_DEPTH_MAX {
                    for arg in cmd.positionals.iter().skip(1) {
                        push_nested_value(&mut stack, arg, depth + 1, home);
                    }
                }
            }
            CommandKind::RunShell => {
                let executes_commands = has_flag(&cmd, b'C');
                if has_flag(&cmd, b'b')
                    && !cmd.positionals.is_empty()
                    && flag_value(&cmd, b'd').map_or(!executes_commands, is_valid_delay)
                {
                    return Some("exit sweep and pending job order");
                }
                if executes_commands
                    && depth < COMMAND_INSPECT_DEPTH_MAX
                    && let Some(first) = cmd.positionals.first()
                {
                    push_nested_value(&mut stack, first, depth + 1, home);
                }
            }
            CommandKind::RefreshClient => {
                if has_subscription_add(&cmd) {
                    return Some("subscription timer");
                }
            }
            _ => {
                if depth < COMMAND_INSPECT_DEPTH_MAX {
                    for arg in &cmd.positionals {
                        if let CommandValue::Block(inner) = arg {
                            for nested in inner {
                                stack.push((nested.clone(), depth + 1));
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn push_nested_value(
    stack: &mut Vec<(Command, usize)>,
    value: &CommandValue,
    next_depth: usize,
    home: Option<&[u8]>,
) {
    match value {
        CommandValue::Block(inner) => {
            for nested in inner {
                stack.push((nested.clone(), next_depth));
            }
        }
        CommandValue::Text(text) => {
            let ctx = ParseContext {
                home,
                user_homes: &[],
                aliases: &[],
                expand: None,
            };
            let mut env = ParseEnv::new();
            if let Ok(parsed) = parse_string(&ctx, &mut env, text).result {
                for nested in parsed {
                    stack.push((nested, next_depth));
                }
            }
        }
    }
}

fn has_flag(cmd: &Command, flag: u8) -> bool {
    cmd.flags.iter().any(|entry| entry.flag == flag)
}

fn has_subscription_add(cmd: &Command) -> bool {
    cmd.flags
        .iter()
        .filter(|entry| entry.flag == b'B')
        .flat_map(|entry| entry.values.iter())
        .any(|raw| is_subscription_add(raw))
}

fn is_subscription_add(raw: &[u8]) -> bool {
    let slice = c_string_prefix(raw);
    let Some(first_colon) = slice.iter().position(|&b| b == b':') else {
        return false;
    };
    let rest = &slice[first_colon + 1..];
    let Some(second_colon) = rest.iter().position(|&b| b == b':') else {
        return false;
    };
    let what = &rest[..second_colon];
    if what.is_empty() || what == b"%*" || what == b"@*" {
        return true;
    }
    let Some(id_bytes) = what.strip_prefix(b"%").or_else(|| what.strip_prefix(b"@")) else {
        return false;
    };
    !id_bytes.is_empty()
        && id_bytes.iter().all(u8::is_ascii_digit)
        && std::str::from_utf8(id_bytes)
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .is_some()
}

fn flag_value(cmd: &Command, flag: u8) -> Option<&[u8]> {
    cmd.flags
        .iter()
        .find(|entry| entry.flag == flag)
        .and_then(|entry| entry.values.last())
        .map(Vec::as_slice)
}

fn is_valid_delay(text: &[u8]) -> bool {
    if text.is_empty() {
        return true;
    }
    let start = text
        .iter()
        .position(|&byte| !(byte == b' ' || (9..=13).contains(&byte)))
        .unwrap_or(text.len());
    let input = &text[start..];
    if input.first() == Some(&b'-') {
        return false;
    }
    let unsigned = input.strip_prefix(b"+").unwrap_or(input);
    let whole_len = unsigned
        .iter()
        .take_while(|&&byte| byte.is_ascii_digit())
        .count();
    let whole = &unsigned[..whole_len];
    let tail = &unsigned[whole_len..];
    let (frac, suffix) = if let Some(after_dot) = tail.strip_prefix(b".") {
        let frac_len = after_dot
            .iter()
            .take_while(|&&byte| byte.is_ascii_digit())
            .count();
        (&after_dot[..frac_len], &after_dot[frac_len..])
    } else {
        (b"".as_slice(), tail)
    };
    !(whole.is_empty() && frac.is_empty()) && suffix.is_empty() && whole.len() <= 9
}

fn wait_child_with_timeout(
    child: &mut std::process::Child,
    rx: &mpsc::Receiver<ReadOutcome>,
    timeout: Duration,
) -> HostReply {
    let deadline = Instant::now() + timeout;
    let mut exit_status: Option<ExitStatus> = None;
    let mut output_bytes: Option<Vec<u8>> = None;

    loop {
        if exit_status.is_none() {
            match child.try_wait() {
                Ok(status) => exit_status = status,
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return HostReply::Failed {
                        reason: os_error_bytes(&error),
                    };
                }
            }
        }
        if output_bytes.is_none() {
            match rx.try_recv() {
                Ok(ReadOutcome::Bytes(bytes)) => output_bytes = Some(bytes),
                Ok(ReadOutcome::Overflow) => {
                    if exit_status.is_none() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return HostReply::Outside("shell job output exceeded limit".to_owned());
                }
                Ok(ReadOutcome::Error(error)) => {
                    if exit_status.is_none() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return HostReply::Failed {
                        reason: os_error_bytes(&error),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    output_bytes = Some(Vec::new());
                }
            }
        }
        if let (Some(status), Some(output)) = (exit_status, output_bytes.as_mut()) {
            return HostReply::JobFinished {
                status: encode_exit_status(status),
                output: std::mem::take(output),
            };
        }
        let now = Instant::now();
        if now >= deadline {
            if exit_status.is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return HostReply::Outside("shell job timed out".to_owned());
        }
        let remaining = deadline.saturating_duration_since(now);
        thread::sleep(remaining.min(Duration::from_millis(JOB_POLL_INTERVAL_MS)));
    }
}

fn encode_exit_status(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    if let Some(signal) = status.signal() {
        return -signal;
    }
    1
}

fn read_bounded_stream(mut reader: impl Read, max_bytes: usize) -> ReadOutcome {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return ReadOutcome::Bytes(out),
            Ok(read_len) => {
                if out.len().saturating_add(read_len) > max_bytes {
                    return ReadOutcome::Overflow;
                }
                out.extend_from_slice(&chunk[..read_len]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return ReadOutcome::Error(error),
        }
    }
}

fn insert_env_pair(map: &mut BTreeMap<Vec<u8>, Vec<u8>>, key: &[u8], value: &[u8]) {
    let clean_key = c_string_prefix(key);
    if clean_key.is_empty() || clean_key.contains(&b'=') {
        return;
    }
    let clean_value = c_string_prefix(value);
    map.insert(clean_key.to_vec(), clean_value.to_vec());
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn is_real_dir(path: &[u8]) -> bool {
    fs::metadata(Path::new(OsStr::from_bytes(path))).is_ok_and(|meta| meta.is_dir())
}

fn canonical_real_dir(path: &[u8]) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let os_path = Path::new(OsStr::from_bytes(path));
    if !fs::metadata(os_path).is_ok_and(|meta| meta.is_dir()) {
        return None;
    }
    match fs::canonicalize(os_path) {
        Ok(canonical) => Some(canonical.into_os_string().as_bytes().to_vec()),
        Err(_) => Some(path.to_vec()),
    }
}

pub(crate) fn os_error_bytes(error: &io::Error) -> Vec<u8> {
    let formatted = error.to_string();
    if let Some(code) = error.raw_os_error() {
        let suffix = format!(" (os error {code})");
        if let Some(stripped) = formatted.strip_suffix(&suffix) {
            return stripped.as_bytes().to_vec();
        }
    }
    formatted.into_bytes()
}

fn glob_real_fs(pattern: &[u8]) -> Result<Vec<Vec<u8>>, GlobFsError> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }
    let parts = split_glob_parts(pattern);
    if parts.len() > GLOB_DEPTH_MAX {
        return Err(GlobFsError::Failed(b"glob pattern too deep"));
    }
    if parts.is_empty() {
        return Ok(vec![b"/".to_vec()]);
    }
    let is_absolute = pattern.starts_with(b"/");
    let trailing_slash = pattern.last() == Some(&b'/');
    let directory_only =
        trailing_slash && parts.last().is_some_and(|(_, part)| has_path_magic(part));

    let mut results = Vec::new();
    let mut stack = vec![RealGlobFrame {
        part_index: 0,
        actual: if is_absolute {
            PathBuf::from("/")
        } else {
            PathBuf::from(".")
        },
        printed: Vec::new(),
    }];
    let mut steps = 0usize;

    while let Some(frame) = stack.pop() {
        steps = steps.saturating_add(1);
        if steps > GLOB_WORK_MAX {
            return Err(GlobFsError::Outside("glob work limit exceeded"));
        }
        if frame.part_index == parts.len() {
            let is_dir = fs::metadata(&frame.actual).is_ok_and(|meta| meta.is_dir());
            if !directory_only || is_dir {
                if results.len() >= GLOB_RESULTS_MAX {
                    return Err(GlobFsError::Outside("too many glob matches"));
                }
                let mut path = frame.printed;
                if trailing_slash && is_dir {
                    path.push(b'/');
                }
                results.push(path);
            }
            continue;
        }
        let (separators, part_pattern) = &parts[frame.part_index];
        let is_last = frame.part_index + 1 == parts.len();
        if !has_path_magic(part_pattern) {
            let name = unescape_glob_literal(part_pattern);
            let next_actual = frame.actual.join(OsStr::from_bytes(&name));
            let exists = if is_last && !trailing_slash {
                fs::symlink_metadata(&next_actual).is_ok()
            } else {
                fs::metadata(&next_actual).is_ok_and(|meta| meta.is_dir())
            };
            if exists {
                let next_printed = join_printed(&frame.printed, separators, &name);
                stack.push(RealGlobFrame {
                    part_index: frame.part_index + 1,
                    actual: next_actual,
                    printed: next_printed,
                });
            }
            continue;
        }
        let Ok(read_dir) = fs::read_dir(&frame.actual) else {
            continue;
        };
        let mut children: Vec<Vec<u8>> = Vec::new();
        if starts_dot(part_pattern) {
            children.push(b".".to_vec());
            children.push(b"..".to_vec());
        }
        for entry_res in read_dir {
            let Ok(entry) = entry_res else {
                continue;
            };
            children.push(entry.file_name().as_bytes().to_vec());
        }
        for child in children {
            if !match_real_glob_part(part_pattern, &child)? {
                continue;
            }
            let next_actual = frame.actual.join(OsStr::from_bytes(&child));
            if !is_last && !fs::metadata(&next_actual).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            let next_printed = join_printed(&frame.printed, separators, &child);
            stack.push(RealGlobFrame {
                part_index: frame.part_index + 1,
                actual: next_actual,
                printed: next_printed,
            });
        }
    }
    results.sort();
    Ok(results)
}

fn join_printed(prefix: &[u8], separators: &[u8], name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + separators.len() + name.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(separators);
    out.extend_from_slice(name);
    out
}

fn split_glob_parts(pattern: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let raw: Vec<&[u8]> = pattern.split(|&byte| byte == b'/').collect();
    let mut out = Vec::new();
    let mut separators = Vec::new();
    for (index, &segment) in raw.iter().enumerate() {
        if segment.is_empty() {
            separators.push(b'/');
            continue;
        }
        let has_rest = index + 1 < raw.len();
        let trailing_slashes = segment.iter().rev().take_while(|&&b| b == b'\\').count();
        let part = if has_rest && trailing_slashes % 2 == 1 {
            segment[..segment.len() - 1].to_vec()
        } else {
            segment.to_vec()
        };
        out.push((std::mem::replace(&mut separators, vec![b'/']), part));
    }
    out
}

fn unescape_glob_literal(segment: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(segment.len());
    let mut index = 0usize;
    while index < segment.len() {
        if segment[index] == b'\\' && index + 1 < segment.len() {
            out.push(segment[index + 1]);
            index += 2;
        } else {
            out.push(segment[index]);
            index += 1;
        }
    }
    out
}

fn starts_dot(pattern: &[u8]) -> bool {
    matches!(pattern, [b'.', ..] | [b'\\', b'.', ..])
}

fn has_character_class(pattern: &[u8]) -> bool {
    let mut index = 0usize;
    while index < pattern.len() {
        if pattern[index] == b'\\' && index + 1 < pattern.len() {
            index += 2;
            continue;
        }
        if pattern[index] == b'[' && pattern.get(index + 1) == Some(&b':') {
            return true;
        }
        index += 1;
    }
    false
}

fn has_path_magic(pattern: &[u8]) -> bool {
    let mut index = 0usize;
    while index < pattern.len() {
        if pattern[index] == b'\\' && index + 1 < pattern.len() {
            index += 2;
            continue;
        }
        if matches!(pattern[index], b'*' | b'?') {
            return true;
        }
        if pattern[index] == b'[' && pattern[index + 1..].contains(&b']') {
            return true;
        }
        index += 1;
    }
    false
}

fn match_real_glob_part(pattern: &[u8], name: &[u8]) -> Result<bool, GlobFsError> {
    if name.first() == Some(&b'.') && !starts_dot(pattern) {
        return Ok(false);
    }
    if has_character_class(pattern) && name.iter().any(|&byte| byte >= 0x80) {
        return Err(GlobFsError::Outside(
            "source-file glob character class locale unavailable",
        ));
    }
    multiplexer_engine::path_glob::matches(pattern, name)
        .map_err(|_| GlobFsError::Outside("glob match step limit exceeded"))
}
