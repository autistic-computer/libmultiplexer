use std::{error::Error, fmt};

/// The most general timers that can be armed at once in [`DeadlineQueue`].
///
/// Status-interval and format-cycle timers live in dedicated per-client tables
/// capped by [`STATUS_INTERVAL_TIMERS_MAX`] and [`FORMAT_CYCLE_TIMERS_MAX`],
/// so they do not count against this limit.
pub const DEADLINES_MAX: usize = 4_096;
/// The most per-client status-interval timers [`DeadlineQueue`] can hold.
pub const STATUS_INTERVAL_TIMERS_MAX: usize = multiplexer_state::CLIENTS_MAX as usize;
/// The most per-client format-cycle timers [`DeadlineQueue`] can hold.
pub const FORMAT_CYCLE_TIMERS_MAX: usize = multiplexer_state::CLIENTS_MAX as usize;
/// Tick period for cycling status formats, in milliseconds.
pub const FORMAT_CYCLE_PERIOD_MS: u64 = 100;

const _: () = assert!(STATUS_INTERVAL_TIMERS_MAX >= multiplexer_state::CLIENTS_MAX as usize);
const _: () = assert!(FORMAT_CYCLE_TIMERS_MAX >= multiplexer_state::CLIENTS_MAX as usize);
const _: () = assert!(FORMAT_CYCLE_PERIOD_MS == 100);

/// Opaque identifier returned by [`DeadlineQueue::arm`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct DeadlineId(u32);

impl DeadlineId {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// What kind of timer a [`DeadlineEntry`] represents.
///
/// Each variant fixes how [`DeadlineEntry::target_id`] is interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeadlineTag {
    /// Window silence alert (`monitor-silence`); `target_id` is a window id.
    SilenceAlert,
    /// Status message expiry (`display-time`); `target_id` is a client id.
    MessageTimeout,
    /// `display-panes` overlay timeout; `target_id` is a pane id.
    DisplayPanes,
    /// Idle lock timeout (`lock-after-time`).
    LockTimeout,
    /// Delayed `run-shell -d` callback; `target_id` is `0`.
    DelayedJob,
    /// Periodic status redraw (`status-interval`); `target_id` is a client id.
    StatusInterval,
    /// Periodic status animation tick; `target_id` is a client id.
    FormatCycle,
    /// Repeatable key-binding window (`repeat-time`); `target_id` is a client
    /// id.
    KeyRepeat,
    /// Periodic hook monitor poll; `target_id` is the internal monitor id.
    HookMonitor,
    /// Control-mode `refresh-client -B` poll; `target_id` is a client id.
    ControlSubscription,
    /// Auto-hide timer for a pane scrollbar; `target_id` is a pane id.
    ScrollbarAutoHide,
    /// Hourly eviction sweep for `#(...)` format jobs; `target_id` is `0`.
    FormatJobTidy,
    /// End of the interval that holds back an automatic rename; `target_id`
    /// is a window id.
    WindowNameCheck,
}

/// One scheduled timer entry drained from [`DeadlineQueue`].
///
/// Entries drained from the dedicated status-interval and format-cycle tables
/// carry a zero [`DeadlineId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeadlineEntry {
    pub id: DeadlineId,
    /// Monotonic timestamp when the timer fires, in milliseconds.
    pub at_ms: u64,
    pub tag: DeadlineTag,
    /// Raw id of the target object, interpreted by `tag`.
    pub target_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClientTimer {
    at_ms: u64,
    target_id: u32,
}

/// Why [`DeadlineQueue::arm`] could not schedule a timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeadlineError {
    /// The general timer table already holds [`DEADLINES_MAX`] entries.
    Full { max: usize },
    /// The 32-bit timer id counter reached `u32::MAX`.
    IdsExhausted,
}

impl fmt::Display for DeadlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Full { max } => write!(f, "deadline queue full (max {max})"),
            Self::IdsExhausted => f.write_str("deadline ids exhausted"),
        }
    }
}

impl Error for DeadlineError {}

/// Ordered queue of monotonic millisecond deadlines for the engine.
///
/// General timers share one table capped at [`DEADLINES_MAX`]. Per-client
/// [`DeadlineTag::StatusInterval`] and [`DeadlineTag::FormatCycle`] timers sit
/// in dedicated tables capped at [`STATUS_INTERVAL_TIMERS_MAX`] and
/// [`FORMAT_CYCLE_TIMERS_MAX`] so general timers cannot crowd out status
/// redraws.
///
/// # Example
///
/// ```
/// use multiplexer_engine::{DeadlineQueue, DeadlineTag};
///
/// let mut queue = DeadlineQueue::new();
/// let late = queue.arm(500, DeadlineTag::SilenceAlert, 1)?;
/// let early = queue.arm(250, DeadlineTag::MessageTimeout, 2)?;
/// assert_eq!(queue.next_deadline(), Some(250));
///
/// let mut due = Vec::new();
/// queue.drain_due(250, &mut due);
/// assert_eq!(due.len(), 1);
/// assert_eq!(due[0].id, early);
/// assert_eq!(queue.next_deadline(), Some(500));
/// assert!(queue.cancel(late));
/// assert!(queue.is_empty());
/// # Ok::<(), multiplexer_engine::DeadlineError>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadlineQueue {
    entries: Vec<DeadlineEntry>,
    status_timers: Vec<ClientTimer>,
    cycle_timers: Vec<ClientTimer>,
    next_id: u32,
    dropped_silence: u32,
}

impl DeadlineQueue {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            status_timers: Vec::new(),
            cycle_timers: Vec::new(),
            next_id: 0,
            dropped_silence: 0,
        }
    }

    pub(crate) fn take_dropped_silence(&mut self) -> u32 {
        let count = self.dropped_silence;
        self.dropped_silence = 0;
        count
    }

    /// Returns the earliest armed timestamp across all tables, in
    /// milliseconds.
    pub fn next_deadline(&self) -> Option<u64> {
        let mut earliest = self.entries.first().map(|entry| entry.at_ms);
        if let Some(status_at) = self.status_timers.first().map(|entry| entry.at_ms) {
            earliest = Some(earliest.map_or(status_at, |cur| cur.min(status_at)));
        }
        if let Some(cycle_at) = self.cycle_timers.first().map(|entry| entry.at_ms) {
            earliest = Some(earliest.map_or(cycle_at, |cur| cur.min(cycle_at)));
        }
        earliest
    }

    /// Returns the earliest armed timestamp matching `tag`, in milliseconds.
    pub fn next_deadline_for(&self, tag: DeadlineTag) -> Option<u64> {
        match tag {
            DeadlineTag::StatusInterval => self.status_timers.first().map(|entry| entry.at_ms),
            DeadlineTag::FormatCycle => self.cycle_timers.first().map(|entry| entry.at_ms),
            DeadlineTag::SilenceAlert
            | DeadlineTag::MessageTimeout
            | DeadlineTag::DisplayPanes
            | DeadlineTag::LockTimeout
            | DeadlineTag::DelayedJob
            | DeadlineTag::KeyRepeat
            | DeadlineTag::HookMonitor
            | DeadlineTag::ControlSubscription
            | DeadlineTag::ScrollbarAutoHide
            | DeadlineTag::FormatJobTidy
            | DeadlineTag::WindowNameCheck => self
                .entries
                .iter()
                .find(|entry| entry.tag == tag)
                .map(|entry| entry.at_ms),
        }
    }

    /// Returns the total number of armed timers across all three tables.
    pub fn len(&self) -> usize {
        self.entries
            .len()
            .saturating_add(self.status_timers.len())
            .saturating_add(self.cycle_timers.len())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.status_timers.is_empty() && self.cycle_timers.is_empty()
    }

    /// Schedules or replaces a client's status-interval timer at `at_ms`.
    ///
    /// # Panics
    ///
    /// Panics if more than [`STATUS_INTERVAL_TIMERS_MAX`] distinct clients
    /// have status timers armed at once.
    pub fn arm_status_interval(&mut self, target_id: u32, at_ms: u64) {
        self.status_timers
            .retain(|entry| entry.target_id != target_id);
        assert!(
            self.status_timers.len() < STATUS_INTERVAL_TIMERS_MAX,
            "status timer table exceeded client limit: len={}, max={STATUS_INTERVAL_TIMERS_MAX}",
            self.status_timers.len()
        );
        insert_client_timer(&mut self.status_timers, ClientTimer { at_ms, target_id });
    }

    /// Schedules a client's format-cycle timer if none is armed yet.
    ///
    /// Returns `true` if a new timer was inserted, or `false` if `target_id`
    /// already has one.
    ///
    /// # Panics
    ///
    /// Panics if more than [`FORMAT_CYCLE_TIMERS_MAX`] distinct clients have
    /// format-cycle timers armed at once.
    pub fn arm_format_cycle_if_absent(&mut self, target_id: u32, at_ms: u64) -> bool {
        if self
            .cycle_timers
            .iter()
            .any(|entry| entry.target_id == target_id)
        {
            return false;
        }
        assert!(
            self.cycle_timers.len() < FORMAT_CYCLE_TIMERS_MAX,
            "cycle timer table exceeded client limit: len={}, max={FORMAT_CYCLE_TIMERS_MAX}",
            self.cycle_timers.len()
        );
        insert_client_timer(&mut self.cycle_timers, ClientTimer { at_ms, target_id });
        true
    }

    pub(crate) fn status_timer_targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.status_timers.iter().map(|entry| entry.target_id)
    }

    pub(crate) fn cycle_timer_targets(&self) -> impl Iterator<Item = u32> + '_ {
        self.cycle_timers.iter().map(|entry| entry.target_id)
    }

    /// Schedules a timer in the general table and returns its [`DeadlineId`].
    ///
    /// # Errors
    ///
    /// Returns [`DeadlineError::Full`] when the general table holds
    /// [`DEADLINES_MAX`] entries, or [`DeadlineError::IdsExhausted`] if the
    /// 32-bit id counter is exhausted. Leaves the queue unchanged on error.
    pub fn arm(
        &mut self,
        at_ms: u64,
        tag: DeadlineTag,
        target_id: u32,
    ) -> Result<DeadlineId, DeadlineError> {
        if self.entries.len() >= DEADLINES_MAX {
            if tag == DeadlineTag::SilenceAlert {
                self.dropped_silence = self.dropped_silence.saturating_add(1);
            }
            return Err(DeadlineError::Full { max: DEADLINES_MAX });
        }
        let id = self.next_id;
        let next = id.checked_add(1).ok_or(DeadlineError::IdsExhausted)?;
        self.next_id = next;
        let entry = DeadlineEntry {
            id: DeadlineId(id),
            at_ms,
            tag,
            target_id,
        };
        let pos = self
            .entries
            .partition_point(|existing| (existing.at_ms, existing.id) <= (entry.at_ms, entry.id));
        self.entries.insert(pos, entry);
        Ok(entry.id)
    }

    /// Removes the general-table timer with `id`, returning `true` if found.
    pub fn cancel(&mut self, id: DeadlineId) -> bool {
        let Some(pos) = self.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        self.entries.remove(pos);
        true
    }

    /// Removes every timer matching `tag` and `target_id` across all tables.
    pub fn cancel_matching(&mut self, tag: DeadlineTag, target_id: u32) {
        match tag {
            DeadlineTag::StatusInterval => {
                self.status_timers
                    .retain(|entry| entry.target_id != target_id);
            }
            DeadlineTag::FormatCycle => {
                self.cycle_timers
                    .retain(|entry| entry.target_id != target_id);
            }
            DeadlineTag::SilenceAlert
            | DeadlineTag::MessageTimeout
            | DeadlineTag::DisplayPanes
            | DeadlineTag::LockTimeout
            | DeadlineTag::DelayedJob
            | DeadlineTag::KeyRepeat
            | DeadlineTag::HookMonitor
            | DeadlineTag::ControlSubscription
            | DeadlineTag::ScrollbarAutoHide
            | DeadlineTag::FormatJobTidy
            | DeadlineTag::WindowNameCheck => {}
        }
        self.entries
            .retain(|entry| !(entry.tag == tag && entry.target_id == target_id));
    }

    /// Moves every timer with `at_ms <= now_ms` into `out`, clearing `out`
    /// first.
    ///
    /// Entries are ordered by `at_ms` ascending. When status-interval or
    /// format-cycle timers are drained in the same call, ties at the same
    /// `at_ms` break by [`DeadlineTag`] order, then `id` and `target_id`.
    pub fn drain_due(&mut self, now_ms: u64, out: &mut Vec<DeadlineEntry>) {
        out.clear();
        let split = self.entries.partition_point(|entry| entry.at_ms <= now_ms);
        out.extend(self.entries.drain(..split));
        let status_split = self
            .status_timers
            .partition_point(|entry| entry.at_ms <= now_ms);
        for timer in self.status_timers.drain(..status_split) {
            out.push(DeadlineEntry {
                id: DeadlineId(0),
                at_ms: timer.at_ms,
                tag: DeadlineTag::StatusInterval,
                target_id: timer.target_id,
            });
        }
        let cycle_split = self
            .cycle_timers
            .partition_point(|entry| entry.at_ms <= now_ms);
        for timer in self.cycle_timers.drain(..cycle_split) {
            out.push(DeadlineEntry {
                id: DeadlineId(0),
                at_ms: timer.at_ms,
                tag: DeadlineTag::FormatCycle,
                target_id: timer.target_id,
            });
        }
        if status_split > 0 || cycle_split > 0 {
            crate::small_sort::sort_stable_by_key(out, |entry| {
                (
                    entry.at_ms,
                    deadline_tag_rank(entry.tag),
                    entry.id,
                    entry.target_id,
                )
            });
        }
    }
}

fn insert_client_timer(timers: &mut Vec<ClientTimer>, timer: ClientTimer) {
    let pos = timers.partition_point(|existing| {
        (existing.at_ms, existing.target_id) <= (timer.at_ms, timer.target_id)
    });
    timers.insert(pos, timer);
}

const fn deadline_tag_rank(tag: DeadlineTag) -> u8 {
    match tag {
        DeadlineTag::SilenceAlert => 0,
        DeadlineTag::MessageTimeout => 1,
        DeadlineTag::DisplayPanes => 2,
        DeadlineTag::LockTimeout => 3,
        DeadlineTag::DelayedJob => 4,
        DeadlineTag::StatusInterval => 5,
        DeadlineTag::FormatCycle => 6,
        DeadlineTag::KeyRepeat => 7,
        DeadlineTag::HookMonitor => 8,
        DeadlineTag::ControlSubscription => 9,
        DeadlineTag::ScrollbarAutoHide => 10,
        DeadlineTag::FormatJobTidy => 11,
        DeadlineTag::WindowNameCheck => 12,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_deadlines_and_drains_due_entries() {
        let mut queue = DeadlineQueue::new();
        assert_eq!(queue.next_deadline(), None);
        assert!(queue.is_empty());

        let id_late = queue.arm(500, DeadlineTag::SilenceAlert, 1).unwrap();
        let id_early = queue.arm(100, DeadlineTag::MessageTimeout, 2).unwrap();
        let id_mid = queue.arm(250, DeadlineTag::LockTimeout, 3).unwrap();
        assert_eq!(queue.len(), 3);
        assert_eq!(queue.next_deadline(), Some(100));

        assert!(queue.cancel(id_early));
        assert!(!queue.cancel(id_early));
        assert_eq!(queue.next_deadline(), Some(250));

        let mut due = Vec::new();
        queue.drain_due(250, &mut due);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, id_mid);
        assert_eq!(queue.next_deadline(), Some(500));

        queue.cancel_matching(DeadlineTag::SilenceAlert, 1);
        assert_eq!(queue.next_deadline(), None);
        assert_eq!(id_late.raw(), 0);
    }

    #[test]
    fn enforces_deadline_maximum() {
        let mut queue = DeadlineQueue::new();
        for index in 0..DEADLINES_MAX {
            let target = u32::try_from(index).unwrap();
            queue
                .arm(u64::from(target), DeadlineTag::DelayedJob, target)
                .unwrap();
        }
        assert_eq!(
            queue.arm(99_999, DeadlineTag::DelayedJob, 0),
            Err(DeadlineError::Full { max: DEADLINES_MAX })
        );
    }

    #[test]
    fn status_and_cycle_timers_arm_and_drain_when_general_table_is_full() {
        let mut queue = DeadlineQueue::new();
        for index in 0..DEADLINES_MAX {
            let target = u32::try_from(index).unwrap();
            queue
                .arm(999_999, DeadlineTag::LockTimeout, target)
                .unwrap();
        }
        assert_eq!(
            queue.arm(500, DeadlineTag::LockTimeout, 0),
            Err(DeadlineError::Full { max: DEADLINES_MAX })
        );

        let clients_max = u32::try_from(STATUS_INTERVAL_TIMERS_MAX).unwrap();
        for cid in 0..clients_max {
            queue.arm_status_interval(cid, 200);
            assert!(queue.arm_format_cycle_if_absent(cid, 100));
        }
        assert!(!queue.arm_format_cycle_if_absent(0, 50));
        assert_eq!(queue.next_deadline(), Some(100));
        assert_eq!(
            queue.len(),
            DEADLINES_MAX + STATUS_INTERVAL_TIMERS_MAX + FORMAT_CYCLE_TIMERS_MAX
        );

        let mut due = Vec::new();
        queue.drain_due(100, &mut due);
        assert_eq!(due.len(), FORMAT_CYCLE_TIMERS_MAX);
        assert!(
            due.iter()
                .all(|entry| entry.tag == DeadlineTag::FormatCycle && entry.at_ms == 100)
        );

        due.clear();
        queue.drain_due(200, &mut due);
        assert_eq!(due.len(), STATUS_INTERVAL_TIMERS_MAX);
        assert!(
            due.iter()
                .all(|entry| entry.tag == DeadlineTag::StatusInterval && entry.at_ms == 200)
        );
        assert_eq!(queue.next_deadline(), Some(999_999));
    }
}
