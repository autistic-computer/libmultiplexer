use std::{cell::RefCell, error::Error, fmt};

use multiplexer_format::{
    CompileError, ExpandError as FormatExpandError, ExpandOutcome, Fixes, Flags, Scratch,
    TEMPLATE_BYTES_MAX, Template, expand as format_expand, expand_verbose as format_expand_verbose,
};

use crate::{
    format_lookup::{
        EngineLookup, FormatScope, LOOKUP_EXTRA_FORMATS_MAX, LOOKUP_EXTRA_LOCALS_MAX,
        LookupScratch, StoreRefs,
    },
    io::PaneFactQuery,
    variables::FormatTarget,
};

pub(crate) const TEMPLATE_CACHE_ENTRIES_MAX: u32 = 4_096;
pub(crate) const TEMPLATE_CACHE_BYTES_MAX: u32 = 524_288;
const INITIAL_HASH_BUCKETS_LEN: usize = 64;
const HASH_BUCKETS_LEN: usize = 8_192;

const NONE_SLOT: u32 = u32::MAX;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

const _: () = assert!(TEMPLATE_CACHE_ENTRIES_MAX > 0);
const _: () = assert!(TEMPLATE_CACHE_ENTRIES_MAX < NONE_SLOT);
const _: () = assert!(TEMPLATE_CACHE_BYTES_MAX > 0);
const _: () = assert!(TEMPLATE_CACHE_BYTES_MAX <= TEMPLATE_BYTES_MAX);
const _: () = assert!(INITIAL_HASH_BUCKETS_LEN.is_power_of_two());
const _: () = assert!(HASH_BUCKETS_LEN.is_power_of_two());
const _: () = assert!(HASH_BUCKETS_LEN >= (TEMPLATE_CACHE_ENTRIES_MAX as usize) * 2);

/// Why expanding or validating a `#{...}` format template stopped.
///
/// Most variants report a compile or expansion limit. [`NeedFacts`] is not a
/// failure: the template read an on-demand pane fact that the host owns, so
/// compute those answers and call again.
///
/// [`NeedFacts`]: Self::NeedFacts
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpandError {
    /// Compiling or expanding the template exceeded the work step limit.
    StepLimit { max: usize },
    /// Expanded output exceeded the byte limit.
    OutputLimit { max: u32 },
    /// Compiling the template hit a length, nesting or storage limit.
    CompileLimit(CompileError),
    /// An internal scratch buffer or local-variable table overflowed.
    ///
    /// Also returned when `extra_locals` exceeds [`LOOKUP_EXTRA_LOCALS_MAX`]
    /// or [`FormatTarget::extra_formats`] exceeds [`LOOKUP_EXTRA_FORMATS_MAX`].
    BufferOverflow,
    /// The template used a format feature that is not built, with the reason.
    NotBuilt(&'static str),
    /// Expansion stopped because it needs host-owned pane facts.
    ///
    /// Answer each [`PaneFactQuery`] from your terminal grids and retry.
    NeedFacts(Vec<PaneFactQuery>),
}

impl ExpandError {
    const fn from_compile(error: CompileError) -> Self {
        match error {
            CompileError::WorkLimitExceeded { max } => Self::StepLimit { max: max as usize },
            CompileError::TemplateTooLong { .. }
            | CompileError::NestingLimitExceeded { .. }
            | CompileError::StorageLimitExceeded { .. } => Self::CompileLimit(error),
        }
    }

    const fn from_format(error: FormatExpandError) -> Self {
        match error {
            FormatExpandError::Outside(reason) => Self::NotBuilt(reason.message()),
            FormatExpandError::StepLimitExceeded { limit } => Self::StepLimit {
                max: limit as usize,
            },
            FormatExpandError::OutputLimitExceeded { max } => Self::OutputLimit { max },
            FormatExpandError::CompileLimitExceeded(err) => Self::from_compile(err),
            FormatExpandError::BufferOverflow => Self::BufferOverflow,
        }
    }
}

impl fmt::Display for ExpandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StepLimit { max } => write!(f, "format expansion exceeded {max} steps"),
            Self::OutputLimit { max } => write!(f, "format expansion exceeded {max} bytes"),
            Self::CompileLimit(err) => write!(f, "format compile limit exceeded: {err}"),
            Self::BufferOverflow => f.write_str("format expansion buffer overflow"),
            Self::NotBuilt(reason) => f.write_str(reason),
            Self::NeedFacts(facts) => {
                write!(f, "format expansion needs {} pane facts", facts.len())
            }
        }
    }
}

impl Error for ExpandError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::CompileLimit(err) => Some(err),
            Self::StepLimit { .. }
            | Self::OutputLimit { .. }
            | Self::BufferOverflow
            | Self::NotBuilt(_)
            | Self::NeedFacts(_) => None,
        }
    }
}

struct CacheEntry {
    hash: u64,
    source: Box<[u8]>,
    template: Template,
    prev: u32,
    next: u32,
    hash_next: u32,
}

enum TemplateHandle {
    Cached(u32),
    Uncached(Template),
}

struct FormatCache {
    slots: Vec<Option<CacheEntry>>,
    free_slots: Vec<u32>,
    buckets: Vec<u32>,
    head: u32,
    tail: u32,
    count: u32,
    total_bytes: u32,
}

impl FormatCache {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            free_slots: Vec::new(),
            buckets: Vec::new(),
            head: NONE_SLOT,
            tail: NONE_SLOT,
            count: 0,
            total_bytes: 0,
        }
    }

    fn bucket_index(&self, hash: u64) -> usize {
        let mask = u64::try_from(self.buckets.len() - 1).expect("bucket mask fits in u64");
        usize::try_from(hash & mask).expect("bucket index fits in usize")
    }

    fn template(&self, slot: u32) -> &Template {
        &self.slots[slot as usize]
            .as_ref()
            .expect("cached template slot is occupied")
            .template
    }

    fn get_or_compile(&mut self, source: &[u8]) -> Result<TemplateHandle, ExpandError> {
        if self.head != NONE_SLOT {
            let head_entry = self.slots[self.head as usize]
                .as_ref()
                .expect("cache head slot is occupied");
            if head_entry.source.as_ref() == source {
                return Ok(TemplateHandle::Cached(self.head));
            }
        }
        let hash = fnv1a_64(source);
        if let Some(slot) = self.find_slot(hash, source) {
            self.move_to_front(slot);
            return Ok(TemplateHandle::Cached(slot));
        }
        let compiled = Template::compile(source).map_err(ExpandError::from_compile)?;
        let Ok(byte_len) = u32::try_from(source.len()) else {
            return Ok(TemplateHandle::Uncached(compiled));
        };
        if byte_len > TEMPLATE_CACHE_BYTES_MAX {
            return Ok(TemplateHandle::Uncached(compiled));
        }
        self.evict_for(byte_len);
        let slot = self.insert_front(hash, source, compiled, byte_len);
        Ok(TemplateHandle::Cached(slot))
    }

    fn find_slot(&self, hash: u64, source: &[u8]) -> Option<u32> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut cursor = self.buckets[self.bucket_index(hash)];
        while cursor != NONE_SLOT {
            let entry = self.slots[cursor as usize]
                .as_ref()
                .expect("bucket chain slot is occupied");
            if entry.hash == hash && entry.source.as_ref() == source {
                return Some(cursor);
            }
            cursor = entry.hash_next;
        }
        None
    }

    fn unlink_bucket(&mut self, hash: u64, target: u32) {
        let bucket = self.bucket_index(hash);
        let head = self.buckets[bucket];
        if head == target {
            let next = self.slots[target as usize]
                .as_ref()
                .expect("unlinked slot is occupied")
                .hash_next;
            self.buckets[bucket] = next;
            return;
        }
        let mut prev = head;
        while prev != NONE_SLOT {
            let next = self.slots[prev as usize]
                .as_ref()
                .expect("bucket prev slot is occupied")
                .hash_next;
            if next == target {
                let after = self.slots[target as usize]
                    .as_ref()
                    .expect("unlinked slot is occupied")
                    .hash_next;
                self.slots[prev as usize]
                    .as_mut()
                    .expect("bucket prev slot is occupied")
                    .hash_next = after;
                return;
            }
            prev = next;
        }
    }

    fn evict_for(&mut self, needed_bytes: u32) {
        while self.count >= TEMPLATE_CACHE_ENTRIES_MAX
            || self.total_bytes.saturating_add(needed_bytes) > TEMPLATE_CACHE_BYTES_MAX
        {
            if self.tail == NONE_SLOT {
                break;
            }
            self.evict_tail();
        }
    }

    fn evict_tail(&mut self) {
        let victim = self.tail;
        assert_ne!(victim, NONE_SLOT, "cannot evict from empty template cache");
        let victim_hash = self.slots[victim as usize]
            .as_ref()
            .expect("cache tail slot is occupied")
            .hash;
        self.unlink_bucket(victim_hash, victim);
        let entry = self.slots[victim as usize]
            .take()
            .expect("cache tail slot is occupied");
        let prev = entry.prev;
        if prev == NONE_SLOT {
            self.head = NONE_SLOT;
            self.tail = NONE_SLOT;
        } else {
            self.slots[prev as usize]
                .as_mut()
                .expect("cache prev slot is occupied")
                .next = NONE_SLOT;
            self.tail = prev;
        }
        let entry_bytes =
            u32::try_from(entry.source.len()).expect("cached template length fits in u32");
        self.total_bytes = self
            .total_bytes
            .checked_sub(entry_bytes)
            .expect("cache total_bytes accounts for evicted entry");
        self.count = self
            .count
            .checked_sub(1)
            .expect("cache count accounts for evicted entry");
        self.free_slots.push(victim);
    }

    fn move_to_front(&mut self, slot: u32) {
        if slot == self.head {
            return;
        }
        let (prev, next) = {
            let entry = self.slots[slot as usize]
                .as_ref()
                .expect("moved cache slot is occupied");
            (entry.prev, entry.next)
        };
        if prev != NONE_SLOT {
            self.slots[prev as usize]
                .as_mut()
                .expect("cache prev slot is occupied")
                .next = next;
        }
        if next == NONE_SLOT {
            self.tail = prev;
        } else {
            self.slots[next as usize]
                .as_mut()
                .expect("cache next slot is occupied")
                .prev = prev;
        }
        let old_head = self.head;
        if old_head != NONE_SLOT {
            self.slots[old_head as usize]
                .as_mut()
                .expect("cache head slot is occupied")
                .prev = slot;
        }
        let moved = self.slots[slot as usize]
            .as_mut()
            .expect("moved cache slot is occupied");
        moved.prev = NONE_SLOT;
        moved.next = old_head;
        self.head = slot;
        if self.tail == NONE_SLOT {
            self.tail = slot;
        }
    }

    fn rehash(&mut self, next_len: usize) {
        self.buckets.clear();
        self.buckets.resize(next_len, NONE_SLOT);
        let mask = u64::try_from(next_len - 1).expect("bucket mask fits in u64");
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if let Some(entry) = slot.as_mut() {
                let bucket =
                    usize::try_from(entry.hash & mask).expect("bucket index fits in usize");
                entry.hash_next = self.buckets[bucket];
                self.buckets[bucket] = u32::try_from(idx).expect("cache slot index fits in u32");
            }
        }
    }

    fn insert_front(&mut self, hash: u64, source: &[u8], template: Template, byte_len: u32) -> u32 {
        if self.buckets.is_empty() {
            self.buckets.resize(INITIAL_HASH_BUCKETS_LEN, NONE_SLOT);
        } else if (self.count as usize) >= self.buckets.len()
            && self.buckets.len() < HASH_BUCKETS_LEN
        {
            let next_len = (self.buckets.len() * 2).min(HASH_BUCKETS_LEN);
            self.rehash(next_len);
        }
        let bucket = self.bucket_index(hash);
        let old_head = self.head;
        let entry = CacheEntry {
            hash,
            source: source.to_vec().into_boxed_slice(),
            template,
            prev: NONE_SLOT,
            next: old_head,
            hash_next: self.buckets[bucket],
        };
        let slot = if let Some(reused) = self.free_slots.pop() {
            self.slots[reused as usize] = Some(entry);
            reused
        } else {
            let next_id = u32::try_from(self.slots.len()).expect("cache slot index fits in u32");
            self.slots.push(Some(entry));
            next_id
        };
        self.buckets[bucket] = slot;
        if old_head == NONE_SLOT {
            self.tail = slot;
        } else {
            self.slots[old_head as usize]
                .as_mut()
                .expect("cache head slot is occupied")
                .prev = slot;
        }
        self.head = slot;
        self.count = self
            .count
            .checked_add(1)
            .expect("cache count bounded by TEMPLATE_CACHE_ENTRIES_MAX");
        self.total_bytes = self
            .total_bytes
            .checked_add(byte_len)
            .expect("cache bytes bounded by TEMPLATE_CACHE_BYTES_MAX");
        assert!(self.count <= TEMPLATE_CACHE_ENTRIES_MAX);
        assert!(self.total_bytes <= TEMPLATE_CACHE_BYTES_MAX);
        slot
    }
}

pub(crate) struct FormatRuntime {
    cache: FormatCache,
    scratch: Scratch<FormatScope>,
    expand_buf: Vec<u8>,
    lookup_scratch: RefCell<LookupScratch>,
}

impl FormatRuntime {
    pub(crate) fn new() -> Self {
        Self {
            cache: FormatCache::new(),
            scratch: Scratch::new(),
            expand_buf: Vec::new(),
            lookup_scratch: RefCell::new(LookupScratch::new()),
        }
    }

    pub(crate) fn validate(&mut self, template: &[u8]) -> Result<(), ExpandError> {
        let _ = self.cache.get_or_compile(template)?;
        Ok(())
    }

    pub(crate) fn expand_into(
        &mut self,
        template: &[u8],
        stores: StoreRefs<'_>,
        target: FormatTarget<'_>,
        now_ms: u64,
        out: &mut Vec<u8>,
    ) -> Result<Fixes, ExpandError> {
        self.expand_into_with_locals(template, stores, target, &[], &[], now_ms, out)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "passes format target, explicit locals, context locals, clock, and output buffer"
    )]
    pub(crate) fn expand_into_with_locals(
        &mut self,
        template: &[u8],
        stores: StoreRefs<'_>,
        target: FormatTarget<'_>,
        extra_locals: &[(&[u8], &[u8])],
        context_locals: &[(&[u8], &[u8])],
        now_ms: u64,
        out: &mut Vec<u8>,
    ) -> Result<Fixes, ExpandError> {
        self.expand_into_with_flags(
            template,
            stores,
            target,
            extra_locals,
            context_locals,
            Flags::PLAIN,
            now_ms,
            out,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "passes format target, explicit locals, context locals, flags, clock, and output buffer"
    )]
    pub(crate) fn expand_into_with_flags(
        &mut self,
        template: &[u8],
        stores: StoreRefs<'_>,
        target: FormatTarget<'_>,
        extra_locals: &[(&[u8], &[u8])],
        context_locals: &[(&[u8], &[u8])],
        flags: Flags,
        now_ms: u64,
        out: &mut Vec<u8>,
    ) -> Result<Fixes, ExpandError> {
        if extra_locals.len() > LOOKUP_EXTRA_LOCALS_MAX
            || target.extra_formats.len() > LOOKUP_EXTRA_FORMATS_MAX
        {
            return Err(ExpandError::BufferOverflow);
        }
        let handle = self.cache.get_or_compile(template)?;
        let compiled = match &handle {
            TemplateHandle::Cached(slot) => self.cache.template(*slot),
            TemplateHandle::Uncached(tpl) => tpl,
        };
        let scope = FormatScope::from_target(stores.state, target, stores.job_tag);
        self.lookup_scratch.borrow_mut().needed_queries.clear();
        let staged_mark = stores
            .format_jobs
            .map(|jobs| jobs.borrow_mut().begin_expansion());
        let lookup = EngineLookup::new(
            stores,
            scope.session,
            target,
            extra_locals,
            context_locals,
            now_ms,
            &self.lookup_scratch,
        );
        let direct = out.is_empty();
        let outcome = if direct {
            format_expand(compiled, &lookup, scope, flags, &mut self.scratch, out)
        } else {
            format_expand(
                compiled,
                &lookup,
                scope,
                flags,
                &mut self.scratch,
                &mut self.expand_buf,
            )
        };
        match outcome {
            Ok(ExpandOutcome::Done(report)) => {
                if let Some(jobs) = stores.format_jobs {
                    jobs.borrow_mut().finish_expansion();
                }
                if !direct {
                    out.extend_from_slice(&self.expand_buf);
                }
                Ok(report.fixes)
            }
            Ok(ExpandOutcome::NeedFacts { .. }) => {
                if let (Some(jobs), Some(mark)) = (stores.format_jobs, staged_mark) {
                    jobs.borrow_mut().rollback_expansion(mark);
                }
                if direct {
                    out.clear();
                }
                let queries = std::mem::take(&mut self.lookup_scratch.borrow_mut().needed_queries);
                Err(ExpandError::NeedFacts(queries))
            }
            Err(error) => {
                if let (Some(jobs), Some(mark)) = (stores.format_jobs, staged_mark) {
                    jobs.borrow_mut().rollback_expansion(mark);
                }
                if direct {
                    out.clear();
                }
                Err(ExpandError::from_format(error))
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "passes format target, explicit locals, context locals, flags, clock, output buffer, and trace sink"
    )]
    pub(crate) fn expand_verbose_into_with_flags(
        &mut self,
        template: &[u8],
        stores: StoreRefs<'_>,
        target: FormatTarget<'_>,
        extra_locals: &[(&[u8], &[u8])],
        context_locals: &[(&[u8], &[u8])],
        flags: Flags,
        now_ms: u64,
        out: &mut Vec<u8>,
        trace: &mut Vec<Vec<u8>>,
    ) -> Result<Fixes, ExpandError> {
        if extra_locals.len() > LOOKUP_EXTRA_LOCALS_MAX
            || target.extra_formats.len() > LOOKUP_EXTRA_FORMATS_MAX
        {
            return Err(ExpandError::BufferOverflow);
        }
        let scope = FormatScope::from_target(stores.state, target, stores.job_tag);
        self.lookup_scratch.borrow_mut().needed_queries.clear();
        let staged_mark = stores
            .format_jobs
            .map(|jobs| jobs.borrow_mut().begin_expansion());
        let lookup = EngineLookup::new(
            stores,
            scope.session,
            target,
            extra_locals,
            context_locals,
            now_ms,
            &self.lookup_scratch,
        );
        let direct = out.is_empty();
        let outcome = format_expand_verbose(
            template,
            &lookup,
            scope,
            flags,
            &mut self.scratch,
            if direct {
                &mut *out
            } else {
                &mut self.expand_buf
            },
            trace,
        );
        match outcome {
            Ok(ExpandOutcome::Done(report)) => {
                if let Some(jobs) = stores.format_jobs {
                    jobs.borrow_mut().finish_expansion();
                }
                if !direct {
                    out.extend_from_slice(&self.expand_buf);
                }
                Ok(report.fixes)
            }
            Ok(ExpandOutcome::NeedFacts { .. }) => {
                if let (Some(jobs), Some(mark)) = (stores.format_jobs, staged_mark) {
                    jobs.borrow_mut().rollback_expansion(mark);
                }
                if direct {
                    out.clear();
                }
                let queries = std::mem::take(&mut self.lookup_scratch.borrow_mut().needed_queries);
                Err(ExpandError::NeedFacts(queries))
            }
            Err(error) => {
                if let (Some(jobs), Some(mark)) = (stores.format_jobs, staged_mark) {
                    jobs.borrow_mut().rollback_expansion(mark);
                }
                if direct {
                    out.clear();
                }
                Err(ExpandError::from_format(error))
            }
        }
    }
}

pub(crate) fn validate_template(template: &[u8]) -> Result<(), ExpandError> {
    let _ = crate::variables::lookup;
    Template::compile(template)
        .map(|_| ())
        .map_err(ExpandError::from_compile)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{EngineStartup, Stores};
    use multiplexer_state::{Limits, NewSessionSpec};

    fn test_stores() -> (Stores, multiplexer_state::SessionId) {
        let limits = Limits {
            sessions: 4,
            windows: 4,
            links: 4,
            panes: 4,
            panes_per_window: 4,
            queue_depth: 8,
        };
        let mut stores = Stores::try_new(limits, &EngineStartup::default()).unwrap();
        let sid = stores.state.allocate_session_id().unwrap();
        let wid = stores.state.allocate_window_id().unwrap();
        let pid = stores.state.allocate_pane_id().unwrap();
        stores
            .state
            .commit_new_session(NewSessionSpec {
                id: sid,
                name: b"work".to_vec(),
                window_id: wid,
                window_name: b"main".to_vec(),
                pane_id: pid,
                pid: 1000,
                width: 80,
                height: 24,
                now_ms: 1000,
            })
            .unwrap();
        stores.reconcile();
        (stores, sid)
    }

    #[test]
    fn cache_evicts_least_recently_used_by_entry_count() {
        let mut cache = FormatCache::new();
        for i in 0..TEMPLATE_CACHE_ENTRIES_MAX {
            let tpl = format!("t{i}");
            let handle = cache.get_or_compile(tpl.as_bytes()).unwrap();
            assert!(matches!(handle, TemplateHandle::Cached(_)));
        }
        assert_eq!(cache.count, TEMPLATE_CACHE_ENTRIES_MAX);
        assert!(cache.find_slot(fnv1a_64(b"t0"), b"t0").is_some());
        let _ = cache.get_or_compile(b"t0").unwrap();
        let _ = cache.get_or_compile(b"extra").unwrap();
        assert_eq!(cache.count, TEMPLATE_CACHE_ENTRIES_MAX);
        assert!(cache.find_slot(fnv1a_64(b"t0"), b"t0").is_some());
        assert!(cache.find_slot(fnv1a_64(b"t1"), b"t1").is_none());
        assert!(cache.find_slot(fnv1a_64(b"extra"), b"extra").is_some());
    }

    #[test]
    fn cache_evicts_by_byte_budget_and_skips_oversized_template() {
        let mut cache = FormatCache::new();
        let half = vec![b'a'; (TEMPLATE_CACHE_BYTES_MAX as usize) / 2];
        let mut second = vec![b'b'; (TEMPLATE_CACHE_BYTES_MAX as usize) / 2];
        second[0] = b'c';
        let _ = cache.get_or_compile(&half).unwrap();
        let _ = cache.get_or_compile(&second).unwrap();
        assert_eq!(cache.count, 2);
        assert_eq!(cache.total_bytes, TEMPLATE_CACHE_BYTES_MAX);

        let small = b"small";
        let _ = cache.get_or_compile(small).unwrap();
        assert_eq!(cache.count, 2);
        assert!(cache.find_slot(fnv1a_64(&half), &half).is_none());
        assert!(cache.find_slot(fnv1a_64(&second), &second).is_some());

        let huge = vec![b'x'; (TEMPLATE_CACHE_BYTES_MAX as usize) + 1];
        let handle = cache.get_or_compile(&huge).unwrap();
        assert!(matches!(handle, TemplateHandle::Uncached(_)));
        assert_eq!(cache.count, 2);
    }

    #[test]
    fn supports_job_and_requests_pane_search_fact_and_appends_into_nonempty_buffer() {
        let (stores, sid) = test_stores();
        let refs = stores.store_refs();
        let target = FormatTarget::from_defaults(&stores.state, Some(sid), None, None);
        let mut runtime = FormatRuntime::new();

        let mut out = b"prefix:".to_vec();
        runtime
            .expand_into(b"#{session_name}", refs, target, 0, &mut out)
            .unwrap();
        assert_eq!(out, b"prefix:work");

        runtime
            .expand_into(b"#(echo hi)", refs, target, 0, &mut out)
            .unwrap();
        assert_eq!(out, b"prefix:work");

        let search_err = runtime
            .expand_into(b"#{C:needle}", refs, target, 0, &mut out)
            .unwrap_err();
        assert_eq!(
            search_err,
            ExpandError::NeedFacts(vec![PaneFactQuery {
                pane: target.pane.unwrap(),
                kind: crate::io::PaneFactQueryKind::PaneSearch {
                    pattern: b"needle".to_vec(),
                    matching: crate::io::PaneSearchMatch::Glob,
                    case: crate::io::PaneSearchCase::Sensitive,
                },
            }])
        );
        assert_eq!(out, b"prefix:work");
    }

    #[test]
    fn validates_adversarial_templates_without_panicking() {
        for input in [
            b"#{".as_slice(),
            b"#{?#{==:1,1},#{#{#{",
            b"#",
            b"###",
            b"#{S:#{W:#{P:#{pane_id}}}}",
            b"#{=999999999:session_name}",
            b"#{R:a,999999999}",
            b"#{e|/:1,0}",
        ] {
            assert!(validate_template(input).is_ok());
        }
    }
}
