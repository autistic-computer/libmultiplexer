use multiplexer_format::{Flags, ValueBuf};
use multiplexer_state::ClientId;

pub use crate::io::FORMAT_JOB_OUTPUT_BYTES_MAX;
use crate::io::RequestId;

/// The most `#(...)` format jobs cached at once across the engine.
pub const FORMAT_JOBS_MAX: usize = 1_024;
/// The longest `#(...)` format job command accepted, in bytes.
///
/// A raw or expanded command past this limit does not start and expands to
/// `<'...' didn't start>`.
pub const FORMAT_JOB_COMMAND_BYTES_MAX: usize = 65_536;
/// The longest single line accepted from a streaming `#(...)` format job, in
/// bytes.
pub const FORMAT_JOB_LINE_BYTES_MAX: usize = 65_536;
/// The most bytes kept across all cached `#(...)` format jobs.
///
/// Covers raw commands, expanded commands, cached output lines and buffered
/// partial lines together.
pub const FORMAT_JOBS_TOTAL_BYTES_MAX: usize = 4_194_304;
/// How often stale `#(...)` format jobs are evicted, in milliseconds.
///
/// Entries not run for at least an hour (`3_600_000` ms) are dropped and any
/// running request for them is cancelled, matching tmux.
pub const FORMAT_JOB_TIDY_INTERVAL_MS: u64 = 3_600_000;

pub(crate) const DIFF_FORMAT_JOB_OUTPUT_LIMIT: &str = "limit.engine.format-job-output";

pub(crate) const FORMAT_TAG_NONE: u32 = 0;
pub(crate) const FORMAT_TAG_WINDOW: u32 = 0x4000_0000;
pub(crate) const FORMAT_TAG_PANE: u32 = 0x8000_0000;

const _: () = assert!(FORMAT_JOBS_MAX > 0);
const _: () = assert!(FORMAT_JOB_COMMAND_BYTES_MAX > 0);
const _: () = assert!(FORMAT_JOB_OUTPUT_BYTES_MAX > 0);
const _: () = assert!(FORMAT_JOB_LINE_BYTES_MAX > 0);
const _: () = assert!(FORMAT_JOBS_TOTAL_BYTES_MAX >= FORMAT_JOB_COMMAND_BYTES_MAX);
const _: () = assert!(FORMAT_JOB_TIDY_INTERVAL_MS == 3_600_000);

#[derive(Clone, Debug, PartialEq, Eq)]
struct FormatJobEntry {
    id: u64,
    client: Option<ClientId>,
    tag: u32,
    cmd: Vec<u8>,
    expanded: Option<Vec<u8>>,
    out: Option<Vec<u8>>,
    pending_line: Vec<u8>,
    last_sec: Option<i64>,
    running_request: Option<RequestId>,
    status: bool,
    updated: bool,
}

impl FormatJobEntry {
    fn byte_len(&self) -> usize {
        self.cmd
            .len()
            .saturating_add(self.expanded.as_ref().map_or(0, Vec::len))
            .saturating_add(self.out.as_ref().map_or(0, Vec::len))
            .saturating_add(self.pending_line.len())
    }
}

#[derive(Clone, Debug)]
struct StagedFormatJob {
    client: Option<ClientId>,
    tag: u32,
    raw_cmd: Vec<u8>,
    expanded_cmd: Vec<u8>,
    force: bool,
    status: bool,
    now_sec: i64,
    directory: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingFormatJobLaunch {
    pub(crate) entry_id: u64,
    pub(crate) client: Option<ClientId>,
    pub(crate) command: Vec<u8>,
    pub(crate) directory: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FormatJobCompleteResult {
    pub(crate) redraw_client: Option<ClientId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StagingMode {
    PerExpansion,
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExpansionMark {
    staged_len: usize,
    cycle_used: bool,
}

pub(crate) struct FormatJobStore {
    entries: Vec<FormatJobEntry>,
    staged: Vec<StagedFormatJob>,
    staging_mode: StagingMode,
    staged_cycle_used: bool,
    pending_launches: Vec<PendingFormatJobLaunch>,
    cancelled_requests: Vec<RequestId>,
    next_id: u64,
    total_bytes: usize,
    tidy_armed: bool,
}

impl FormatJobStore {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            staged: Vec::new(),
            staging_mode: StagingMode::PerExpansion,
            staged_cycle_used: false,
            pending_launches: Vec::new(),
            cancelled_requests: Vec::new(),
            next_id: 1,
            total_bytes: 0,
            tidy_armed: false,
        }
    }

    pub(crate) fn has_pending_work(&self) -> bool {
        !self.pending_launches.is_empty() || !self.cancelled_requests.is_empty()
    }

    pub(crate) const fn tidy_armed(&self) -> bool {
        self.tidy_armed
    }

    pub(crate) const fn set_tidy_armed(&mut self, armed: bool) {
        self.tidy_armed = armed;
    }

    pub(crate) fn begin_batch(&mut self) {
        self.staged.clear();
        self.staged_cycle_used = false;
        self.staging_mode = StagingMode::Batch;
    }

    pub(crate) fn commit_batch(&mut self) {
        self.staging_mode = StagingMode::PerExpansion;
        self.staged_cycle_used = false;
        self.commit_staged();
    }

    pub(crate) fn commit_batch_taking_cycle(&mut self) -> bool {
        let cycle_used = self.staged_cycle_used;
        self.staging_mode = StagingMode::PerExpansion;
        self.staged_cycle_used = false;
        self.commit_staged();
        cycle_used
    }

    pub(crate) fn discard_batch(&mut self) {
        self.staging_mode = StagingMode::PerExpansion;
        self.staged_cycle_used = false;
        self.staged.clear();
    }

    pub(crate) const fn stage_cycle_used(&mut self) {
        if matches!(self.staging_mode, StagingMode::Batch) {
            self.staged_cycle_used = true;
        }
    }

    pub(crate) fn begin_expansion(&mut self) -> ExpansionMark {
        match self.staging_mode {
            StagingMode::PerExpansion => {
                self.staged.clear();
                self.staged_cycle_used = false;
                ExpansionMark {
                    staged_len: 0,
                    cycle_used: false,
                }
            }
            StagingMode::Batch => ExpansionMark {
                staged_len: self.staged.len(),
                cycle_used: self.staged_cycle_used,
            },
        }
    }

    pub(crate) fn finish_expansion(&mut self) {
        if self.staging_mode == StagingMode::PerExpansion {
            self.staged_cycle_used = false;
            self.commit_staged();
        }
    }

    pub(crate) fn rollback_expansion(&mut self, mark: ExpansionMark) {
        self.staged.truncate(mark.staged_len);
        self.staged_cycle_used = mark.cycle_used;
    }

    pub(crate) fn take_pending_launches(&mut self, out: &mut Vec<PendingFormatJobLaunch>) {
        out.append(&mut self.pending_launches);
    }

    pub(crate) fn take_cancelled_requests(&mut self, out: &mut Vec<RequestId>) {
        out.append(&mut self.cancelled_requests);
    }

    fn find_index(&self, client: Option<ClientId>, tag: u32, raw_cmd: &[u8]) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.client == client && entry.tag == tag && entry.cmd == raw_cmd)
    }

    pub(crate) fn lookup_readonly(
        &self,
        client: Option<ClientId>,
        tag: u32,
        raw_cmd: &[u8],
        out: &mut ValueBuf<'_>,
    ) {
        if raw_cmd.len() > FORMAT_JOB_COMMAND_BYTES_MAX {
            let _ = push_didnt_start(raw_cmd, out);
            return;
        }
        if let Some(idx) = self.find_index(client, tag, raw_cmd)
            && let Some(bytes) = self.entries[idx].out.as_deref()
        {
            let _ = out.push_bytes(bytes);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "evaluates cached #() output and stages job launch without mutating state during expansion"
    )]
    pub(crate) fn lookup_and_stage(
        &mut self,
        client: Option<ClientId>,
        tag: u32,
        flags: Flags,
        raw_cmd: &[u8],
        expanded_cmd: &[u8],
        now_sec: i64,
        directory: Option<&[u8]>,
        out: &mut ValueBuf<'_>,
    ) {
        if raw_cmd.len() > FORMAT_JOB_COMMAND_BYTES_MAX
            || expanded_cmd.len() > FORMAT_JOB_COMMAND_BYTES_MAX
        {
            let _ = push_didnt_start(raw_cmd, out);
            return;
        }
        let existing = self
            .find_index(client, tag, raw_cmd)
            .map(|idx| &self.entries[idx]);
        let (changed, running, last_sec, existing_out) = match existing {
            Some(entry) => (
                entry.expanded.as_deref() != Some(expanded_cmd),
                entry.running_request.is_some(),
                entry.last_sec,
                entry.out.as_deref(),
            ),
            None => (true, false, None, None),
        };
        let force = changed || flags.force;
        let should_run = force || (!running && last_sec != Some(now_sec));
        let not_ready = !should_run
            && running
            && last_sec.is_some_and(|last| now_sec.saturating_sub(last) > 1)
            && existing_out.is_none();
        if not_ready {
            let _ = push_not_ready(raw_cmd, out);
        } else if let Some(bytes) = existing_out {
            let _ = out.push_bytes(bytes);
        }
        if self.staged.len() < FORMAT_JOBS_MAX {
            self.staged.push(StagedFormatJob {
                client,
                tag,
                raw_cmd: raw_cmd.to_vec(),
                expanded_cmd: expanded_cmd.to_vec(),
                force: flags.force,
                status: flags.status,
                now_sec,
                directory: directory.map(<[u8]>::to_vec),
            });
        }
    }

    pub(crate) fn commit_staged(&mut self) {
        if self.staged.is_empty() {
            return;
        }
        let actions = std::mem::take(&mut self.staged);
        for action in actions {
            self.apply_staged(action);
        }
    }

    fn ensure_entry(
        &mut self,
        client: Option<ClientId>,
        tag: u32,
        raw_cmd: Vec<u8>,
    ) -> Option<usize> {
        if let Some(existing) = self.find_index(client, tag, &raw_cmd) {
            return Some(existing);
        }
        if self.entries.len() >= FORMAT_JOBS_MAX
            || self.total_bytes.saturating_add(raw_cmd.len()) > FORMAT_JOBS_TOTAL_BYTES_MAX
        {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(raw_cmd.len());
        self.entries.push(FormatJobEntry {
            id,
            client,
            tag,
            cmd: raw_cmd,
            expanded: None,
            out: None,
            pending_line: Vec::new(),
            last_sec: None,
            running_request: None,
            status: false,
            updated: false,
        });
        Some(self.entries.len() - 1)
    }

    fn apply_staged(&mut self, action: StagedFormatJob) {
        let Some(idx) = self.ensure_entry(action.client, action.tag, action.raw_cmd) else {
            return;
        };

        let mut changed = false;
        let old_exp_len = self.entries[idx].expanded.as_ref().map_or(0, Vec::len);
        if self.entries[idx].expanded.as_deref() != Some(action.expanded_cmd.as_slice()) {
            let next_total = self
                .total_bytes
                .saturating_sub(old_exp_len)
                .saturating_add(action.expanded_cmd.len());
            if next_total <= FORMAT_JOBS_TOTAL_BYTES_MAX {
                self.total_bytes = next_total;
                self.entries[idx].expanded = Some(action.expanded_cmd.clone());
            }
            changed = true;
        }
        let force = changed || action.force;
        let running = self.entries[idx].running_request.is_some();
        let last_sec = self.entries[idx].last_sec;

        if force && let Some(old_req) = self.entries[idx].running_request.take() {
            self.cancelled_requests.push(old_req);
            self.clear_pending_line(idx);
        }

        if force || (!running && last_sec != Some(action.now_sec)) {
            self.entries[idx].running_request = None;
            self.entries[idx].last_sec = Some(action.now_sec);
            self.entries[idx].updated = false;
            self.clear_pending_line(idx);
            let entry_id = self.entries[idx].id;
            let client = self.entries[idx].client;
            self.pending_launches.push(PendingFormatJobLaunch {
                entry_id,
                client,
                command: action.expanded_cmd,
                directory: action.directory,
            });
        } else if running
            && last_sec.is_some_and(|last| action.now_sec.saturating_sub(last) > 1)
            && self.entries[idx].out.is_none()
        {
            let msg = format_not_ready_bytes(&self.entries[idx].cmd);
            self.replace_entry_out(idx, msg);
        }

        if action.status {
            self.entries[idx].status = true;
        }
    }

    pub(crate) fn has_entry(&self, entry_id: u64) -> bool {
        self.entries.iter().any(|entry| entry.id == entry_id)
    }

    pub(crate) fn attach_request(&mut self, entry_id: u64, request: RequestId) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == entry_id) else {
            return false;
        };
        entry.running_request = Some(request);
        true
    }

    pub(crate) fn mark_launch_failed(&mut self, entry_id: u64) -> Option<ClientId> {
        let idx = self.entries.iter().position(|entry| entry.id == entry_id)?;
        let msg = format_didnt_start_bytes(&self.entries[idx].cmd);
        self.replace_entry_out(idx, msg);
        self.clear_pending_line(idx);
        self.entries[idx].running_request = None;
        if self.entries[idx].status {
            self.entries[idx].status = false;
            self.entries[idx].client
        } else {
            None
        }
    }

    pub(crate) fn is_tracked_request(&self, request: RequestId) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.running_request == Some(request))
    }

    pub(crate) fn job_output(
        &mut self,
        request: RequestId,
        data: &[u8],
        now_sec: i64,
    ) -> Result<Option<FormatJobCompleteResult>, Vec<u8>> {
        if data.len() > FORMAT_JOB_OUTPUT_BYTES_MAX {
            return Err(format!(
                "format job output too large ({} bytes, max {FORMAT_JOB_OUTPUT_BYTES_MAX})",
                data.len()
            )
            .into_bytes());
        }
        let Some(idx) = self
            .entries
            .iter()
            .position(|entry| entry.running_request == Some(request))
        else {
            return Ok(None);
        };
        let got_line = self.consume_chunk(idx, data)?;
        if !got_line {
            return Ok(None);
        }
        let redraw_client =
            if self.entries[idx].status && self.entries[idx].last_sec != Some(now_sec) {
                self.entries[idx].last_sec = Some(now_sec);
                self.entries[idx].client
            } else {
                None
            };
        Ok(Some(FormatJobCompleteResult { redraw_client }))
    }

    pub(crate) fn complete_job(
        &mut self,
        request: RequestId,
        output: &[u8],
    ) -> Result<Option<FormatJobCompleteResult>, Vec<u8>> {
        let Some(idx) = self
            .entries
            .iter()
            .position(|entry| entry.running_request == Some(request))
        else {
            return Ok(None);
        };
        self.entries[idx].running_request = None;
        if output.len() > FORMAT_JOB_OUTPUT_BYTES_MAX {
            self.clear_pending_line(idx);
            return Err(format!(
                "format job output too large ({} bytes, max {FORMAT_JOB_OUTPUT_BYTES_MAX})",
                output.len()
            )
            .into_bytes());
        }
        if let Err(err) = self.consume_chunk(idx, output) {
            self.clear_pending_line(idx);
            return Err(err);
        }
        let tail = std::mem::take(&mut self.entries[idx].pending_line);
        self.total_bytes = self.total_bytes.saturating_sub(tail.len());
        if (!tail.is_empty() || !self.entries[idx].updated) && !self.replace_entry_out(idx, tail) {
            return Err(format!(
                "format job store exceeded byte limit (max {FORMAT_JOBS_TOTAL_BYTES_MAX})"
            )
            .into_bytes());
        }
        let redraw_client = if self.entries[idx].status {
            self.entries[idx].status = false;
            self.entries[idx].client
        } else {
            None
        };
        Ok(Some(FormatJobCompleteResult { redraw_client }))
    }

    pub(crate) fn fail_job(&mut self, request: RequestId) -> Option<FormatJobCompleteResult> {
        let idx = self
            .entries
            .iter()
            .position(|entry| entry.running_request == Some(request))?;
        self.entries[idx].running_request = None;
        self.clear_pending_line(idx);
        let msg = format_didnt_start_bytes(&self.entries[idx].cmd);
        let _ = self.replace_entry_out(idx, msg);
        let redraw_client = if self.entries[idx].status {
            self.entries[idx].status = false;
            self.entries[idx].client
        } else {
            None
        };
        Some(FormatJobCompleteResult { redraw_client })
    }

    pub(crate) fn tidy(&mut self, now_sec: i64) -> Vec<RequestId> {
        let mut cancelled = Vec::new();
        let mut idx = 0usize;
        while idx < self.entries.len() {
            let stale = self.entries[idx]
                .last_sec
                .is_some_and(|last| last <= now_sec && now_sec.saturating_sub(last) >= 3_600);
            if stale {
                let removed = self.entries.swap_remove(idx);
                self.total_bytes = self.total_bytes.saturating_sub(removed.byte_len());
                if let Some(req) = removed.running_request {
                    cancelled.push(req);
                }
            } else {
                idx += 1;
            }
        }
        cancelled
    }

    pub(crate) fn lost_client(&mut self, client: ClientId) -> Vec<RequestId> {
        let mut cancelled = Vec::new();
        let mut idx = 0usize;
        while idx < self.entries.len() {
            if self.entries[idx].client == Some(client) {
                let removed = self.entries.swap_remove(idx);
                self.total_bytes = self.total_bytes.saturating_sub(removed.byte_len());
                if let Some(req) = removed.running_request {
                    cancelled.push(req);
                }
            } else {
                idx += 1;
            }
        }
        self.pending_launches
            .retain(|launch| launch.client != Some(client));
        cancelled
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.staged.clear();
        self.pending_launches.clear();
        self.cancelled_requests.clear();
        self.total_bytes = 0;
        self.tidy_armed = false;
    }

    fn clear_pending_line(&mut self, idx: usize) {
        let len = self.entries[idx].pending_line.len();
        if len > 0 {
            self.entries[idx].pending_line.clear();
            self.total_bytes = self.total_bytes.saturating_sub(len);
        }
    }

    fn append_pending_chunk(&mut self, idx: usize, data: &[u8]) -> Result<(), Vec<u8>> {
        let new_len = self.entries[idx]
            .pending_line
            .len()
            .saturating_add(data.len());
        if new_len > FORMAT_JOB_LINE_BYTES_MAX {
            return Err(format!(
                "format job line too large ({new_len} bytes, max {FORMAT_JOB_LINE_BYTES_MAX})"
            )
            .into_bytes());
        }
        let next_total = self.total_bytes.saturating_add(data.len());
        if next_total > FORMAT_JOBS_TOTAL_BYTES_MAX {
            return Err(format!(
                "format job store exceeded byte limit (max {FORMAT_JOBS_TOTAL_BYTES_MAX})"
            )
            .into_bytes());
        }
        self.entries[idx].pending_line.extend_from_slice(data);
        self.total_bytes = next_total;
        Ok(())
    }

    fn consume_chunk(&mut self, idx: usize, data: &[u8]) -> Result<bool, Vec<u8>> {
        if data.is_empty() {
            return Ok(false);
        }
        let Some(first_eol) = data.iter().position(|&b| b == b'\n' || b == b'\r') else {
            self.append_pending_chunk(idx, data)?;
            return Ok(false);
        };

        let first_line_len = self.entries[idx]
            .pending_line
            .len()
            .saturating_add(first_eol);
        if first_line_len > FORMAT_JOB_LINE_BYTES_MAX {
            return Err(format!(
                "format job line too large ({first_line_len} bytes, max {FORMAT_JOB_LINE_BYTES_MAX})"
            )
            .into_bytes());
        }

        let (last_from_data, tail) = scan_chunk_lines(data, first_eol);
        if tail.len() > FORMAT_JOB_LINE_BYTES_MAX {
            return Err(format!(
                "format job line too large ({} bytes, max {FORMAT_JOB_LINE_BYTES_MAX})",
                tail.len()
            )
            .into_bytes());
        }

        let new_out_len = last_from_data.map_or(first_line_len, |(start, end)| end - start);
        let old_out_len = self.entries[idx].out.as_ref().map_or(0, Vec::len);
        let old_pending_len = self.entries[idx].pending_line.len();
        let next_total = self
            .total_bytes
            .saturating_sub(old_out_len)
            .saturating_sub(old_pending_len)
            .saturating_add(new_out_len)
            .saturating_add(tail.len());
        if next_total > FORMAT_JOBS_TOTAL_BYTES_MAX {
            return Err(format!(
                "format job store exceeded byte limit (max {FORMAT_JOBS_TOTAL_BYTES_MAX})"
            )
            .into_bytes());
        }

        let new_out = if let Some((start, end)) = last_from_data {
            data[start..end].to_vec()
        } else {
            let mut line = Vec::with_capacity(first_line_len);
            line.extend_from_slice(&self.entries[idx].pending_line);
            line.extend_from_slice(&data[..first_eol]);
            line
        };
        self.entries[idx].out = Some(new_out);
        self.entries[idx].pending_line.clear();
        self.entries[idx].pending_line.extend_from_slice(tail);
        self.entries[idx].updated = true;
        self.total_bytes = next_total;
        Ok(true)
    }

    fn replace_entry_out(&mut self, idx: usize, value: Vec<u8>) -> bool {
        let old_len = self.entries[idx].out.as_ref().map_or(0, Vec::len);
        let next_total = self
            .total_bytes
            .saturating_sub(old_len)
            .saturating_add(value.len());
        if next_total > FORMAT_JOBS_TOTAL_BYTES_MAX {
            return false;
        }
        self.total_bytes = next_total;
        self.entries[idx].out = Some(value);
        true
    }
}

fn skip_eol_run(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() && (data[pos] == b'\n' || data[pos] == b'\r') {
        pos += 1;
    }
    pos
}

fn scan_chunk_lines(data: &[u8], first_eol: usize) -> (Option<(usize, usize)>, &[u8]) {
    let mut pos = skip_eol_run(data, first_eol);
    let mut last_from_data: Option<(usize, usize)> = None;
    while pos < data.len() {
        let start = pos;
        while pos < data.len() && data[pos] != b'\n' && data[pos] != b'\r' {
            pos += 1;
        }
        if pos < data.len() {
            last_from_data = Some((start, pos));
            pos = skip_eol_run(data, pos);
        } else {
            pos = start;
            break;
        }
    }
    (last_from_data, &data[pos..])
}

fn push_not_ready(cmd: &[u8], out: &mut ValueBuf<'_>) -> bool {
    out.push_bytes(b"<'") && out.push_bytes(cmd) && out.push_bytes(b"' not ready>")
}

fn push_didnt_start(cmd: &[u8], out: &mut ValueBuf<'_>) -> bool {
    out.push_bytes(b"<'") && out.push_bytes(cmd) && out.push_bytes(b"' didn't start>")
}

fn format_not_ready_bytes(cmd: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cmd.len().saturating_add(14));
    out.extend_from_slice(b"<'");
    out.extend_from_slice(cmd);
    out.extend_from_slice(b"' not ready>");
    out
}

fn format_didnt_start_bytes(cmd: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(cmd.len().saturating_add(17));
    out.extend_from_slice(b"<'");
    out.extend_from_slice(cmd);
    out.extend_from_slice(b"' didn't start>");
    out
}
