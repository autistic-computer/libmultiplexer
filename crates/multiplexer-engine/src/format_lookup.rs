use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
};

use multiplexer_format::{
    ClientQuery, EnvironmentScope, Flags, FormatJobOutcome, LOOKUP_VALUE_BYTES_MAX, Locals, Lookup,
    LookupMode, LoopKind, LoopRowSink, NeededFact, ObjectKind, OptionScope, Order, OutsideReason,
    PaneFact as FormatPaneFact, PaneId as FormatPaneId, PaneSearchOutcome, RowKind, SortCriteria,
    SortDirection, TimeZone, Value, ValueBuf,
};
use multiplexer_options::{
    ArrayKey, ArrayKeyRef, Node, OPTION_RENAMES, OPTION_TABLE, OptionEntry, OptionSpec,
    OptionStore, OptionValue, PaneId as OptPaneId, ScalarValue, SessionId as OptSessionId,
    WindowId as OptWindowId, parse_array_key_ref,
};
use multiplexer_state::{
    ClientId, PaneDetail, PaneFlags, PaneId, PaneRect, SessionId, State, WindowId,
    WindowLinkSnapshot, WindowSnapshot, buffers,
    environment::{self, SessionKey, Visibility},
    keys,
};
use multiplexer_text::{
    colour::{Colour, FLAG_THEME},
    push_display,
};

use crate::{
    clients::ClientFlags,
    format_jobs::{FORMAT_TAG_NONE, FORMAT_TAG_PANE, FORMAT_TAG_WINDOW, FormatJobStore},
    io::{
        ClientKind, MouseFactScreen, PANE_FACT_QUERIES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX,
        PaneFactAnswer, PaneFactAnswerValue, PaneFactQuery, PaneFactQueryKindRef, PaneFactQueryRef,
        PaneSearchCase, PaneSearchMatch, ResolvedFactValue, TerminalFeatures,
    },
    stores::{ClientMeta, HostInfo, PaneMeta},
    variables::{self, FormatKind, FormatTarget, FormatVariable, VariableView},
};

const VAR_SCRATCH_INITIAL_CAP: usize = 256;
/// The most per-call local variables accepted during one format expansion.
pub const LOOKUP_EXTRA_LOCALS_MAX: usize = 256;
/// The most [`FormatTarget::extra_formats`] entries accepted per expansion.
pub const LOOKUP_EXTRA_FORMATS_MAX: usize = 256;
/// The largest option or variable value formatted into lookup scratch, in
/// bytes.
pub const LOOKUP_SCRATCH_BYTES_MAX: usize = LOOKUP_VALUE_BYTES_MAX as usize;
const LOOKUP_KEY_BYTES_MAX: usize = 4_096;
const LOOKUP_COUNT_BYTES_MAX: usize = 32;
const TZ_HOURS_MAX: i64 = 24;
const THEME_COLOUR_COUNT: usize = 10;

const _: () = assert!(LOOKUP_EXTRA_LOCALS_MAX > 0);
const _: () = assert!(LOOKUP_EXTRA_FORMATS_MAX > 0);
const _: () = assert!(LOOKUP_SCRATCH_BYTES_MAX >= VAR_SCRATCH_INITIAL_CAP);
const _: () = assert!(LOOKUP_KEY_BYTES_MAX > 0);
const _: () = assert!(LOOKUP_COUNT_BYTES_MAX >= 20);

const DARK_THEME_OPTIONS: [&[u8]; THEME_COLOUR_COUNT] = [
    b"dark-theme-black",
    b"dark-theme-white",
    b"dark-theme-light-grey",
    b"dark-theme-dark-grey",
    b"dark-theme-green",
    b"dark-theme-yellow",
    b"dark-theme-red",
    b"dark-theme-blue",
    b"dark-theme-cyan",
    b"dark-theme-magenta",
];

const LIGHT_THEME_OPTIONS: [&[u8]; THEME_COLOUR_COUNT] = [
    b"light-theme-black",
    b"light-theme-white",
    b"light-theme-light-grey",
    b"light-theme-dark-grey",
    b"light-theme-green",
    b"light-theme-yellow",
    b"light-theme-red",
    b"light-theme-blue",
    b"light-theme-cyan",
    b"light-theme-magenta",
];

const UTC_SPELLINGS: [&[u8]; 12] = [
    b"UTC",
    b"UTC0",
    b"UTC+0",
    b"UTC-0",
    b"<UTC>0",
    b"Etc/UTC",
    b"UCT",
    b"Etc/UCT",
    b"Universal",
    b"Etc/Universal",
    b"Zulu",
    b"Etc/Zulu",
];

const GMT_SPELLINGS: [&[u8]; 9] = [
    b"GMT",
    b"GMT0",
    b"GMT+0",
    b"GMT-0",
    b"<GMT>0",
    b"Etc/GMT",
    b"Etc/GMT0",
    b"Etc/GMT+0",
    b"Etc/GMT-0",
];

const _: () = {
    let mut i = 0;
    while i < OPTION_TABLE.len() {
        let name = OPTION_TABLE[i].name;
        let mut j = 0;
        while j < name.len() {
            assert!(name[j] != b'_');
            j += 1;
        }
        i += 1;
    }
    let mut r = 0;
    while r < OPTION_RENAMES.len() {
        let name = OPTION_RENAMES[r].from;
        let mut j = 0;
        while j < name.len() {
            assert!(name[j] != b'_');
            j += 1;
        }
        r += 1;
    }
};

const fn bytes_cmp(left: &[u8], right: &[u8]) -> Ordering {
    let len = if left.len() < right.len() {
        left.len()
    } else {
        right.len()
    };
    let mut idx = 0;
    while idx < len {
        if left[idx] < right[idx] {
            return Ordering::Less;
        }
        if left[idx] > right[idx] {
            return Ordering::Greater;
        }
        idx += 1;
    }
    if left.len() < right.len() {
        Ordering::Less
    } else if left.len() > right.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn empty_variable(_view: &VariableView<'_>, _out: &mut Vec<u8>) {}

const fn variable_count() -> usize {
    let mut total = 0;
    let mut group = 0;
    while group < variables::ALL_GROUPS.len() {
        total += variables::ALL_GROUPS[group].len();
        group += 1;
    }
    total
}

const VARIABLE_COUNT: usize = variable_count();

#[derive(Clone, Copy)]
enum FastVar {
    Eval,
    PaneId,
    PaneIndex,
    PaneWidth,
    PaneHeight,
    PaneFloatingFlag,
    PaneActive,
    PaneDead,
    HistorySize,
    HistoryBytes,
    HistoryLimit,
    SessionWindows,
    ServerSessions,
}

#[derive(Clone, Copy)]
struct SortedVariable {
    var: FormatVariable,
    fast: FastVar,
}

const fn classify_fast_var(name: &[u8]) -> FastVar {
    if matches!(bytes_cmp(name, b"pane_id"), Ordering::Equal) {
        FastVar::PaneId
    } else if matches!(bytes_cmp(name, b"pane_index"), Ordering::Equal) {
        FastVar::PaneIndex
    } else if matches!(bytes_cmp(name, b"pane_width"), Ordering::Equal) {
        FastVar::PaneWidth
    } else if matches!(bytes_cmp(name, b"pane_height"), Ordering::Equal) {
        FastVar::PaneHeight
    } else if matches!(bytes_cmp(name, b"pane_floating_flag"), Ordering::Equal) {
        FastVar::PaneFloatingFlag
    } else if matches!(bytes_cmp(name, b"pane_active"), Ordering::Equal) {
        FastVar::PaneActive
    } else if matches!(bytes_cmp(name, b"pane_dead"), Ordering::Equal) {
        FastVar::PaneDead
    } else if matches!(bytes_cmp(name, b"history_size"), Ordering::Equal) {
        FastVar::HistorySize
    } else if matches!(bytes_cmp(name, b"history_bytes"), Ordering::Equal) {
        FastVar::HistoryBytes
    } else if matches!(bytes_cmp(name, b"history_limit"), Ordering::Equal) {
        FastVar::HistoryLimit
    } else if matches!(bytes_cmp(name, b"session_windows"), Ordering::Equal) {
        FastVar::SessionWindows
    } else if matches!(bytes_cmp(name, b"server_sessions"), Ordering::Equal) {
        FastVar::ServerSessions
    } else {
        FastVar::Eval
    }
}

const fn build_sorted_variables() -> [SortedVariable; VARIABLE_COUNT] {
    let mut table = [SortedVariable {
        var: FormatVariable {
            name: b"",
            eval: empty_variable,
        },
        fast: FastVar::Eval,
    }; VARIABLE_COUNT];
    let mut pos = 0;
    let mut group = 0;
    while group < variables::ALL_GROUPS.len() {
        let entries = variables::ALL_GROUPS[group];
        let mut idx = 0;
        while idx < entries.len() {
            table[pos] = SortedVariable {
                var: entries[idx],
                fast: classify_fast_var(entries[idx].name),
            };
            pos += 1;
            idx += 1;
        }
        group += 1;
    }
    let gaps = [57usize, 23, 10, 4, 1];
    let mut g = 0;
    while g < gaps.len() {
        let gap = gaps[g];
        let mut i = gap;
        while i < VARIABLE_COUNT {
            let item = table[i];
            let mut j = i;
            while j >= gap
                && matches!(
                    bytes_cmp(item.var.name, table[j - gap].var.name),
                    Ordering::Less
                )
            {
                table[j] = table[j - gap];
                j -= gap;
            }
            table[j] = item;
            i += 1;
        }
        g += 1;
    }
    table
}

const fn build_var_buckets(table: &[SortedVariable; VARIABLE_COUNT]) -> [(usize, usize); 256] {
    let mut buckets = [(0usize, 0usize); 256];
    let mut i = 0;
    while i < VARIABLE_COUNT {
        let byte = table[i].var.name[0] as usize;
        let start = i;
        while i < VARIABLE_COUNT && table[i].var.name[0] as usize == byte {
            i += 1;
        }
        buckets[byte] = (start, i);
    }
    buckets
}

static SORTED_VARIABLES: [SortedVariable; VARIABLE_COUNT] = build_sorted_variables();
static VAR_BUCKETS: [(usize, usize); 256] = build_var_buckets(&SORTED_VARIABLES);

const _: () = {
    let mut i = 1;
    while i < SORTED_VARIABLES.len() {
        assert!(matches!(
            bytes_cmp(
                SORTED_VARIABLES[i - 1].var.name,
                SORTED_VARIABLES[i].var.name
            ),
            Ordering::Less
        ));
        i += 1;
    }
};

fn simple_query_ref(pane: PaneId, fact: FormatPaneFact) -> Option<PaneFactQueryRef<'static>> {
    match fact {
        FormatPaneFact::HistoryAllBytes => Some(PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::HistoryAllBytes,
        }),
        _ => None,
    }
}

pub(crate) fn query_from_view(view: &VariableView<'_>) -> Option<PaneFactQuery> {
    let fact = view.take_needed_fact()?;
    let pane = PaneId::new(fact.pane.raw());
    if let Some((x, y, screen)) = view.take_needed_mouse() {
        mouse_query_ref(pane, fact.fact, x, y, screen).map(PaneFactQueryRef::to_owned)
    } else {
        simple_query_ref(pane, fact.fact).map(PaneFactQueryRef::to_owned)
    }
}

fn mouse_query_ref(
    pane: PaneId,
    fact: FormatPaneFact,
    x: u32,
    y: u32,
    screen: MouseFactScreen,
) -> Option<PaneFactQueryRef<'static>> {
    let kind = match fact {
        FormatPaneFact::MouseWord => PaneFactQueryKindRef::MouseWord { x, y, screen },
        FormatPaneFact::MouseLine => PaneFactQueryKindRef::MouseLine { y, screen },
        FormatPaneFact::MouseHyperlink => PaneFactQueryKindRef::MouseHyperlink { x, y, screen },
        _ => return None,
    };
    Some(PaneFactQueryRef { pane, kind })
}

fn lookup_resolved_fact<'a>(
    resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    resolved_answers: &'a [PaneFactAnswer<'a>],
    query: PaneFactQueryRef<'_>,
) -> Option<PaneFactAnswerValue<'a>> {
    if !resolved_answers.is_empty()
        && let Some(answer) = resolved_answers
            .iter()
            .rev()
            .find(|answer| answer.query == query)
    {
        return Some(answer.value);
    }
    if !resolved_facts.is_empty()
        && let Some((_, value)) = resolved_facts
            .iter()
            .rev()
            .find(|(existing, _)| existing.as_ref() == query)
    {
        return Some(value.as_answer());
    }
    None
}

impl VariableView<'_> {
    /// Records that the target pane needs `fact` from the host and clears
    /// `out`.
    ///
    /// Does nothing when [`FormatTarget::pane`] is `None`.
    pub fn need_fact(&self, fact: FormatPaneFact, out: &mut Vec<u8>) {
        if let Some(pane) = self.target.pane {
            self.need_fact_for(pane, fact, out);
        }
    }

    /// Records that `pane` needs `fact` from the host and clears `out`.
    ///
    /// Stops the current format expansion with [`ExpandError::NeedFacts`] so
    /// the host can answer the query.
    ///
    /// [`ExpandError::NeedFacts`]: crate::ExpandError::NeedFacts
    pub fn need_fact_for(&self, pane: PaneId, fact: FormatPaneFact, out: &mut Vec<u8>) {
        out.clear();
        self.needed_fact.set(Some(NeededFact {
            pane: FormatPaneId::new(pane.raw()),
            fact,
        }));
    }

    pub(crate) fn query_fact(&self, pane: PaneId, fact: FormatPaneFact, out: &mut Vec<u8>) {
        let Some(query) = simple_query_ref(pane, fact) else {
            return;
        };
        if let Some(answer) =
            lookup_resolved_fact(self.resolved_facts, self.resolved_answers, query)
        {
            if let PaneFactAnswerValue::Bytes(bytes) = answer {
                self.mark_present();
                out.extend_from_slice(bytes);
            }
            return;
        }
        self.need_fact_for(pane, fact, out);
    }

    pub(crate) fn query_mouse_fact(
        &self,
        pane: PaneId,
        fact: FormatPaneFact,
        x: u32,
        y: u32,
        screen: MouseFactScreen,
        out: &mut Vec<u8>,
    ) {
        let Some(query) = mouse_query_ref(pane, fact, x, y, screen) else {
            return;
        };
        if let Some(answer) =
            lookup_resolved_fact(self.resolved_facts, self.resolved_answers, query)
        {
            if let PaneFactAnswerValue::Bytes(bytes) = answer {
                self.mark_present();
                out.extend_from_slice(bytes);
            }
            return;
        }
        out.clear();
        self.needed_mouse.set(Some((x, y, screen)));
        self.needed_fact.set(Some(NeededFact {
            pane: FormatPaneId::new(pane.raw()),
            fact,
        }));
    }

    pub(crate) fn take_needed_fact(&self) -> Option<NeededFact> {
        self.needed_fact.take()
    }

    pub(crate) fn take_needed_mouse(&self) -> Option<(u32, u32, MouseFactScreen)> {
        self.needed_mouse.take()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FormatScope {
    pub(crate) session: Option<SessionId>,
    pub(crate) window_index: Option<u32>,
    pub(crate) window: Option<WindowId>,
    pub(crate) pane: Option<PaneId>,
    pub(crate) client: Option<ClientId>,
    pub(crate) kind: FormatKind,
    pub(crate) tag: u32,
    is_root: bool,
}

impl FormatScope {
    pub(crate) fn from_target(state: &State, target: FormatTarget<'_>, tag: u32) -> Self {
        if target.session.is_none()
            && target.window.is_none()
            && target.pane.is_none()
            && target.buffer.is_none()
            && target.client.is_some()
        {
            let mut scope = Self::from_defaults(state, target.client, None, None, None, tag);
            scope.is_root = true;
            if target.kind != FormatKind::Unknown {
                scope.kind = target.kind;
            }
            return scope;
        }
        Self {
            session: target.session,
            window_index: target.window_index,
            window: target.window,
            pane: target.pane,
            client: target.client,
            kind: target.kind,
            tag,
            is_root: true,
        }
    }

    pub(crate) fn from_defaults(
        state: &State,
        client: Option<ClientId>,
        session: Option<SessionId>,
        window_index: Option<u32>,
        pane: Option<PaneId>,
        tag: u32,
    ) -> Self {
        let kind = if pane.is_some() {
            FormatKind::Pane
        } else if window_index.is_some() {
            FormatKind::Window
        } else if session.is_some() {
            FormatKind::Session
        } else {
            FormatKind::Unknown
        };
        let resolved_session =
            session.or_else(|| client.and_then(|cid| state.client(cid).and_then(|c| c.session)));
        let resolved_index = window_index.or_else(|| {
            resolved_session.and_then(|sid| state.session(sid).map(|s| s.current_window_index))
        });
        let resolved_window = resolved_session
            .zip(resolved_index)
            .and_then(|(sid, idx)| state.window_link(sid, idx).map(|link| link.window))
            .or_else(|| pane.and_then(|pid| state.pane(pid).map(|p| p.window)));
        let resolved_pane = pane
            .or_else(|| resolved_window.and_then(|wid| state.window(wid).map(|w| w.active_pane)));
        Self {
            session: resolved_session,
            window_index: resolved_index,
            window: resolved_window,
            pane: resolved_pane,
            client,
            kind,
            tag,
            is_root: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct StoreRefs<'a> {
    pub(crate) state: &'a State,
    pub(crate) options: &'a OptionStore,
    pub(crate) environment: &'a environment::Store,
    pub(crate) buffers: &'a buffers::Store,
    pub(crate) keys: &'a keys::Store,
    pub(crate) clients: &'a [ClientMeta],
    pub(crate) client_store: &'a crate::clients::ClientStore,
    pub(crate) modes: &'a crate::modes::ModeStore,
    pub(crate) alerts: &'a crate::alerts::AlertsState,
    pub(crate) panes: &'a [PaneMeta],
    pub(crate) host_info: &'a HostInfo,
    pub(crate) paths: crate::stores::Paths,
    pub(crate) startup_time_zone: Option<&'a [u8]>,
    pub(crate) mouse_event: Option<&'a crate::modes::MouseEventData>,
    pub(crate) codepoint_widths: &'a crate::stores::CodepointWidthTable,
    pub(crate) format_jobs: Option<&'a RefCell<FormatJobStore>>,
    pub(crate) resolved_facts: &'a [(PaneFactQuery, ResolvedFactValue)],
    pub(crate) resolved_answers: &'a [PaneFactAnswer<'a>],
    pub(crate) job_client: Option<ClientId>,
    pub(crate) job_directory: Option<&'a [u8]>,
    pub(crate) job_tag: u32,
    pub(crate) job_read_only: bool,
    pub(crate) caller_environment: &'a [(Vec<u8>, Vec<u8>)],
}

impl<'a> StoreRefs<'a> {
    fn client_meta(self, id: ClientId) -> Option<&'a ClientMeta> {
        let index = self.clients.binary_search_by_key(&id, |c| c.id).ok()?;
        Some(&self.clients[index])
    }

    fn pane_meta(self, id: PaneId) -> Option<&'a PaneMeta> {
        let index = self.panes.binary_search_by_key(&id, |p| p.id).ok()?;
        Some(&self.panes[index])
    }

    fn variable_view(
        self,
        scope: FormatScope,
        base_target: FormatTarget<'a>,
        now_ms: u64,
    ) -> VariableView<'a> {
        VariableView {
            state: self.state,
            options: self.options,
            environment: self.environment,
            buffers: self.buffers,
            keys: self.keys,
            clients: self.clients,
            client_store: self.client_store,
            modes: self.modes,
            alerts: self.alerts,
            panes: self.panes,
            host_info: self.host_info,
            paths: self.paths,
            now_ms,
            mouse_event: self.mouse_event.copied(),
            target: FormatTarget {
                session: scope.session,
                window_index: scope.window_index,
                window: scope.window,
                pane: scope.pane,
                client: scope.client,
                kind: scope.kind,
                buffer: base_target.buffer.filter(|_| scope.is_root),
                line: base_target.line.filter(|_| scope.is_root),
                ..base_target
            },
            resolved_facts: self.resolved_facts,
            resolved_answers: self.resolved_answers,
            needed_fact: Cell::new(None),
            needed_mouse: Cell::new(None),
            present: Cell::new(false),
        }
    }
}

pub(crate) struct LookupScratch {
    var_buf: Vec<u8>,
    key_buf: Vec<u8>,
    count_buf: Vec<u8>,
    sessions: Vec<SessionId>,
    sorted_sessions: Vec<(u32, SessionId)>,
    links: Vec<WindowLinkSnapshot>,
    sorted_links: Vec<(u32, WindowLinkSnapshot)>,
    panes: Vec<PaneId>,
    sorted_panes: Vec<(u32, PaneId)>,
    clients: Vec<ClientId>,
    sorted_clients: Vec<(u32, ClientId)>,
    pub(crate) needed_queries: Vec<PaneFactQuery>,
}

impl LookupScratch {
    pub(crate) fn new() -> Self {
        Self {
            var_buf: Vec::with_capacity(VAR_SCRATCH_INITIAL_CAP),
            key_buf: Vec::new(),
            count_buf: Vec::new(),
            sessions: Vec::new(),
            sorted_sessions: Vec::new(),
            links: Vec::new(),
            sorted_links: Vec::new(),
            panes: Vec::new(),
            sorted_panes: Vec::new(),
            clients: Vec::new(),
            sorted_clients: Vec::new(),
            needed_queries: Vec::new(),
        }
    }

    pub(crate) fn push_needed_query(&mut self, query: PaneFactQuery) {
        if self.needed_queries.contains(&query) {
            return;
        }
        if self.needed_queries.len() < PANE_FACT_QUERIES_MAX {
            self.needed_queries.push(query);
        }
    }
}

pub(crate) struct EngineLookup<'a> {
    stores: StoreRefs<'a>,
    base_target: FormatTarget<'a>,
    extra_locals: &'a [(&'a [u8], &'a [u8])],
    context_locals: &'a [(&'a [u8], &'a [u8])],
    now_ms: u64,
    scratch: &'a RefCell<LookupScratch>,
    cached_pane: Cell<Option<(PaneId, Option<PaneDetail<'a>>)>>,
    cached_window: Cell<Option<(WindowId, Option<WindowSnapshot<'a>>)>>,
    cached_rect: Cell<Option<(PaneId, PaneRect)>>,
    global_env_empty: bool,
    initial_session_env: Option<(SessionId, Option<&'a environment::Environment>)>,
}

impl<'a> EngineLookup<'a> {
    pub(crate) fn new(
        stores: StoreRefs<'a>,
        initial_session: Option<SessionId>,
        base_target: FormatTarget<'a>,
        extra_locals: &'a [(&'a [u8], &'a [u8])],
        context_locals: &'a [(&'a [u8], &'a [u8])],
        now_ms: u64,
        scratch: &'a RefCell<LookupScratch>,
    ) -> Self {
        let global_env_empty = stores.environment.global().is_empty();
        let initial_session_env = initial_session.map(|sid| {
            let env = stores
                .environment
                .session(SessionKey::new(sid.raw()))
                .filter(|env| !env.is_empty());
            (sid, env)
        });
        let extra_locals = if extra_locals.len() > LOOKUP_EXTRA_LOCALS_MAX {
            &extra_locals[..LOOKUP_EXTRA_LOCALS_MAX]
        } else {
            extra_locals
        };
        let base_target = if base_target.extra_formats.len() > LOOKUP_EXTRA_FORMATS_MAX {
            FormatTarget {
                extra_formats: &base_target.extra_formats[..LOOKUP_EXTRA_FORMATS_MAX],
                ..base_target
            }
        } else {
            base_target
        };
        Self {
            stores,
            base_target,
            extra_locals,
            context_locals,
            now_ms,
            scratch,
            cached_pane: Cell::new(None),
            cached_window: Cell::new(None),
            cached_rect: Cell::new(None),
            global_env_empty,
            initial_session_env,
        }
    }

    fn pane_detail(&self, id: PaneId) -> Option<PaneDetail<'a>> {
        if let Some((cached_id, detail)) = self.cached_pane.get()
            && cached_id == id
        {
            return detail;
        }
        let detail = self.stores.state.pane_detail(id);
        self.cached_pane.set(Some((id, detail)));
        detail
    }

    fn window_snapshot(&self, id: WindowId) -> Option<WindowSnapshot<'a>> {
        if let Some((cached_id, snap)) = self.cached_window.get()
            && cached_id == id
        {
            return snap;
        }
        let snap = self.stores.state.window(id);
        self.cached_window.set(Some((id, snap)));
        snap
    }

    fn target_pane_and_window(
        &self,
        scope: FormatScope,
    ) -> Option<(WindowSnapshot<'a>, PaneDetail<'a>)> {
        let pane = self.pane_detail(scope.pane?)?;
        let window = self.window_snapshot(pane.window)?;
        Some((window, pane))
    }

    fn effective_pane_rect(
        &self,
        scope: FormatScope,
        window: &WindowSnapshot<'a>,
        pane: &PaneDetail<'a>,
    ) -> PaneRect {
        if let Some((cached_id, rect)) = self.cached_rect.get()
            && cached_id == pane.id
        {
            return rect;
        }
        let view = self
            .stores
            .variable_view(scope, self.base_target, self.now_ms);
        let rect = variables::pane::pane_effective_rect(&view, window, pane, false);
        self.cached_rect.set(Some((pane.id, rect)));
        rect
    }

    fn lookup_environment(&self, scope: FormatScope, name: &[u8]) -> Option<&'a [u8]> {
        if let Some(sid) = scope.session {
            let session_env = match self.initial_session_env {
                Some((cached_sid, env)) if cached_sid == sid => env,
                _ => self
                    .stores
                    .environment
                    .session(SessionKey::new(sid.raw()))
                    .filter(|env| !env.is_empty()),
            };
            if let Some(env) = session_env
                && let Some(entry) = env.find(name)
            {
                return entry.value;
            }
        }
        if self.global_env_empty {
            return None;
        }
        self.stores
            .environment
            .global()
            .find(name)
            .and_then(|entry| entry.value)
    }

    fn eval_fast_var(
        &self,
        fast: FastVar,
        scope: FormatScope,
        out: &mut ValueBuf<'_>,
    ) -> Option<Value<'static>> {
        match fast {
            FastVar::Eval => None,
            FastVar::SessionWindows => Some(
                scope
                    .session
                    .and_then(|id| self.stores.state.session(id))
                    .map_or(Value::Missing, |s| {
                        Value::Unsigned(u64::from(s.window_count))
                    }),
            ),
            FastVar::ServerSessions => Some(Value::Unsigned(u64::from(
                self.stores.state.session_count(),
            ))),
            FastVar::HistoryLimit => Some(self.eval_fast_history_limit(scope)),
            FastVar::PaneId
            | FastVar::PaneIndex
            | FastVar::PaneWidth
            | FastVar::PaneHeight
            | FastVar::PaneFloatingFlag
            | FastVar::PaneActive
            | FastVar::PaneDead
            | FastVar::HistorySize
            | FastVar::HistoryBytes => Some(self.eval_pane_fast_var(fast, scope, out)),
        }
    }

    fn eval_pane_fast_var(
        &self,
        fast: FastVar,
        scope: FormatScope,
        out: &mut ValueBuf<'_>,
    ) -> Value<'static> {
        let Some((window, pane)) = self.target_pane_and_window(scope) else {
            return Value::Missing;
        };
        match fast {
            FastVar::PaneId => {
                out.push_byte(b'%');
                out.push_u64(u64::from(pane.id.raw()));
                Value::Buffered
            }
            FastVar::PaneIndex => Value::Unsigned(u64::from(pane.index)),
            FastVar::PaneWidth => {
                let rect = self.effective_pane_rect(scope, &window, &pane);
                Value::Unsigned(u64::from(rect.width))
            }
            FastVar::PaneHeight => {
                let rect = self.effective_pane_rect(scope, &window, &pane);
                Value::Unsigned(u64::from(rect.height))
            }
            FastVar::PaneFloatingFlag => {
                Value::Unsigned(u64::from(pane.flags.contains(PaneFlags::FLOATING)))
            }
            FastVar::PaneActive => Value::Unsigned(u64::from(window.active_pane == pane.id)),
            FastVar::PaneDead => Value::Unsigned(u64::from(
                self.stores
                    .pane_meta(pane.id)
                    .is_some_and(|meta| meta.dead_status.is_some()),
            )),
            FastVar::HistorySize => Value::Unsigned(
                self.stores
                    .pane_meta(pane.id)
                    .map_or(0, |meta| u64::from(meta.history.size)),
            ),
            FastVar::HistoryBytes => Value::Unsigned(
                self.stores
                    .pane_meta(pane.id)
                    .map_or(0, |meta| meta.history.bytes),
            ),
            FastVar::Eval
            | FastVar::HistoryLimit
            | FastVar::SessionWindows
            | FastVar::ServerSessions => Value::Missing,
        }
    }

    fn eval_fast_history_limit(&self, scope: FormatScope) -> Value<'static> {
        const DEFAULT_HISTORY_LIMIT: u32 = 2_000;
        let Some((window, _)) = self.target_pane_and_window(scope) else {
            return Value::Missing;
        };
        let node = self
            .stores
            .state
            .first_window_link(window.id)
            .map(|link| link.session)
            .or(scope.session)
            .map_or(Node::GlobalSession, |sid| {
                Node::Session(OptSessionId(sid.raw()))
            });
        let limit = read_option_u32(
            self.stores.options,
            node,
            b"history-limit",
            DEFAULT_HISTORY_LIMIT,
        );
        Value::Unsigned(u64::from(limit))
    }

    fn lookup_registered(
        &self,
        scope: FormatScope,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Option<Value<'static>> {
        let first = *name.first()?;
        let (start, end) = VAR_BUCKETS[first as usize];
        if start == end {
            return None;
        }
        let slice = &SORTED_VARIABLES[start..end];
        let index = slice
            .binary_search_by(|entry| entry.var.name.cmp(name))
            .ok()?;
        let entry = slice[index];
        if let Some(fast) = self.eval_fast_var(entry.fast, scope, out) {
            return Some(fast);
        }
        let eval = entry.var.eval;
        let view = self
            .stores
            .variable_view(scope, self.base_target, self.now_ms);
        let mut scratch = self.scratch.borrow_mut();
        scratch.var_buf.clear();
        eval(&view, &mut scratch.var_buf);
        if let Some(fact) = view.take_needed_fact() {
            let pane = PaneId::new(fact.pane.raw());
            let query = if let Some((x, y, screen)) = view.take_needed_mouse() {
                mouse_query_ref(pane, fact.fact, x, y, screen).map(PaneFactQueryRef::to_owned)
            } else {
                simple_query_ref(pane, fact.fact).map(PaneFactQueryRef::to_owned)
            };
            if let Some(query) = query {
                scratch.push_needed_query(query);
            }
            return Some(Value::NeedFact(fact));
        }
        if scratch.var_buf.is_empty() {
            if view.is_present() {
                return Some(Value::Text(b""));
            }
            return Some(Value::Missing);
        }
        let _ = out.push_bytes(&scratch.var_buf);
        Some(Value::Buffered)
    }

    fn lookup_option<'b>(
        &'b self,
        scope: FormatScope,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Option<Value<'b>> {
        if !name.starts_with(b"@") && name.contains(&b'_') {
            return None;
        }
        let (base, key) = parse_option_key(name)?;
        let entry = find_option_entry(self.stores.options, scope, base)?;
        let mut scratch = self.scratch.borrow_mut();
        Some(format_option_entry(entry, key, &mut scratch.var_buf, out))
    }

    fn tz_value(&self) -> Option<&[u8]> {
        if let Some(env_tz) = self
            .stores
            .environment
            .global()
            .find(b"TZ")
            .and_then(|entry| entry.value)
            && parse_time_zone(env_tz).is_some()
        {
            return Some(env_tz);
        }
        self.stores.startup_time_zone
    }
}

impl Lookup for EngineLookup<'_> {
    type Scope = FormatScope;

    fn lookup<'a>(
        &'a self,
        scope: Self::Scope,
        mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(value) = locals.get(name) {
            return Value::Text(value);
        }
        if scope.is_root
            && let Some(&(_, value)) = self
                .extra_locals
                .iter()
                .rev()
                .find(|&&(key, _)| key == name)
        {
            return Value::Text(value);
        }
        if let Some((_, value)) = self
            .base_target
            .extra_formats
            .iter()
            .rev()
            .find(|(key, _)| key.as_slice() == name)
        {
            return Value::Text(value.as_slice());
        }
        if let Some(&(_, value)) = self
            .context_locals
            .iter()
            .rev()
            .find(|&&(key, _)| key == name)
        {
            return Value::Text(value);
        }
        if scope.is_root
            && name == b"line"
            && let Some(line) = self.base_target.line
        {
            return Value::Unsigned(u64::from(line));
        }
        if let Some(value) = self.lookup_registered(scope, name, out) {
            return value;
        }
        if let Some(value) = self.lookup_option(scope, name, out) {
            return value;
        }
        if mode == LookupMode::Ordinary
            && let Some(value) = self.lookup_environment(scope, name)
        {
            return Value::Text(value);
        }
        Value::Missing
    }

    fn has_object(&self, scope: Self::Scope, kind: ObjectKind) -> bool {
        match kind {
            ObjectKind::Session => scope
                .session
                .is_some_and(|id| self.stores.state.session(id).is_some()),
            ObjectKind::Window => scope
                .window
                .is_some_and(|id| self.stores.state.window(id).is_some()),
            ObjectKind::Pane => scope
                .pane
                .is_some_and(|id| self.stores.state.pane(id).is_some()),
        }
    }

    fn name_exists(&self, scope: Self::Scope, kind: ObjectKind, name: &[u8]) -> bool {
        match kind {
            ObjectKind::Session => self.stores.state.session_by_name(name).is_some(),
            ObjectKind::Window => {
                let Some(session_id) = scope.session else {
                    return false;
                };
                let mut scratch = self.scratch.borrow_mut();
                self.stores
                    .state
                    .collect_session_links(session_id, &mut scratch.links);
                scratch.links.iter().any(|link| {
                    self.stores
                        .state
                        .window(link.window)
                        .is_some_and(|window| c_string(window.name) == name)
                })
            }
            ObjectKind::Pane => false,
        }
    }

    fn client_query<'a>(&'a self, scope: Self::Scope, query: ClientQuery, name: &[u8]) -> &'a [u8] {
        let Some(client_id) = scope.client else {
            return b"";
        };
        let Some(client) = self.stores.state.client(client_id) else {
            return b"";
        };
        if client.session.is_none() {
            return b"";
        }
        let Some(meta) = self.stores.client_meta(client_id) else {
            return b"";
        };
        if meta.kind != ClientKind::Terminal {
            return b"";
        }
        match query {
            ClientQuery::Feature => {
                if has_terminal_feature(meta.features, name) {
                    b"1"
                } else {
                    b"0"
                }
            }
            ClientQuery::Capability => b"0",
            ClientQuery::Environment => b"",
        }
    }

    fn theme_colour(&self, scope: Self::Scope, index: u32) -> Option<i32> {
        let _ = scope.client?;
        let slot = usize::try_from(index).ok()?;
        if slot >= THEME_COLOUR_COUNT {
            return None;
        }
        let mode = match self
            .stores
            .options
            .get_only(Node::Server, b"theme")
            .map(|entry| &entry.value)
        {
            Some(OptionValue::Scalar(ScalarValue::Choice(choice))) => *choice,
            _ => 0,
        };
        if mode == 1 {
            return None;
        }
        let option_name = if mode == 2 {
            LIGHT_THEME_OPTIONS[slot]
        } else {
            DARK_THEME_OPTIONS[slot]
        };
        let entry = self.stores.options.get_only(Node::Server, option_name)?;
        let OptionValue::Scalar(ScalarValue::String(bytes)) = &entry.value else {
            return Some(Colour::DEFAULT.raw());
        };
        let Some(colour) = Colour::parse(bytes) else {
            return Some(Colour::DEFAULT.raw());
        };
        if (colour.raw().cast_unsigned() & FLAG_THEME) != 0 {
            return Some(Colour::DEFAULT.raw());
        }
        Some(colour.raw())
    }

    fn loop_rows(
        &self,
        scope: Self::Scope,
        kind: LoopKind,
        sort: SortCriteria,
        sink: &mut LoopRowSink<'_, Self::Scope>,
    ) {
        let mut scratch = self.scratch.borrow_mut();
        match kind {
            LoopKind::Sessions => {
                push_session_rows(self.stores, scope, sort, &mut scratch, sink);
            }
            LoopKind::Windows => {
                push_window_rows(self.stores, scope, sort, &mut scratch, sink);
            }
            LoopKind::Panes => {
                push_pane_rows(self.stores, scope, sort, &mut scratch, sink);
            }
            LoopKind::Clients => {
                push_client_rows(self.stores, scope, sort, &mut scratch, sink);
            }
            LoopKind::Options(opt_scope) => {
                push_option_rows(self.stores, scope, opt_scope, &mut scratch, sink);
            }
            LoopKind::Environment(env_scope) => {
                push_environment_rows(self.stores, scope, env_scope, sink);
            }
        }
    }

    fn loop_error(
        &self,
        scope: Self::Scope,
        kind: LoopKind,
        _sort: SortCriteria,
    ) -> Option<OutsideReason> {
        match kind {
            LoopKind::Environment(EnvironmentScope::Client) if scope.client.is_some() => {
                Some(OutsideReason::Observation)
            }
            LoopKind::Sessions
            | LoopKind::Windows
            | LoopKind::Panes
            | LoopKind::Clients
            | LoopKind::Options(_)
            | LoopKind::Environment(_) => None,
        }
    }

    fn now_seconds(&self) -> i64 {
        i64::try_from(self.now_ms.div_euclid(1_000)).unwrap_or(i64::MAX)
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        parse_time_zone(self.tz_value()?)
    }

    fn origin_ms(&self) -> u64 {
        self.now_ms
    }

    fn on_cycle_used(&self) {
        if !self.stores.job_read_only
            && self.base_target.client.is_some()
            && let Some(jobs) = self.stores.format_jobs
        {
            jobs.borrow_mut().stage_cycle_used();
        }
    }

    fn utc_timestamps(&self) -> bool {
        self.tz_value().is_some_and(is_utc_tz)
    }

    fn char_width_override(&self, code_point: u32) -> Option<u32> {
        self.stores.codepoint_widths.override_for(code_point)
    }

    fn pane_search(
        &self,
        scope: Self::Scope,
        term: &[u8],
        regex: bool,
        ignore_case: bool,
    ) -> PaneSearchOutcome {
        let Some(pane) = scope.pane else {
            return PaneSearchOutcome::NoPane;
        };
        if self.stores.state.pane(pane).is_none() {
            return PaneSearchOutcome::NoPane;
        }
        if term.len() > PANE_SEARCH_PATTERN_BYTES_MAX {
            return PaneSearchOutcome::LimitExceeded {
                max: u32::try_from(PANE_SEARCH_PATTERN_BYTES_MAX).unwrap_or(u32::MAX),
            };
        }
        let matching = if regex {
            PaneSearchMatch::Regex
        } else {
            PaneSearchMatch::Glob
        };
        let case = if ignore_case {
            PaneSearchCase::Insensitive
        } else {
            PaneSearchCase::Sensitive
        };
        let query = PaneFactQueryRef {
            pane,
            kind: PaneFactQueryKindRef::PaneSearch {
                pattern: term,
                matching,
                case,
            },
        };
        if let Some(answer) = lookup_resolved_fact(
            self.stores.resolved_facts,
            self.stores.resolved_answers,
            query,
        ) {
            let line = match answer {
                PaneFactAnswerValue::Search {
                    matched_row: Some(row),
                } => row.saturating_add(1),
                PaneFactAnswerValue::Search { matched_row: None }
                | PaneFactAnswerValue::Missing
                | PaneFactAnswerValue::Bytes(_) => 0,
            };
            return PaneSearchOutcome::Matched {
                pane: FormatPaneId::new(pane.raw()),
                line,
            };
        }
        self.scratch
            .borrow_mut()
            .push_needed_query(query.to_owned());
        PaneSearchOutcome::NeedFact {
            pane: FormatPaneId::new(pane.raw()),
        }
    }

    fn supports_jobs(&self) -> bool {
        self.stores.format_jobs.is_some()
    }

    fn format_job(
        &self,
        scope: Self::Scope,
        flags: Flags,
        raw_command: &[u8],
        expanded_command: &[u8],
        out: &mut ValueBuf<'_>,
    ) -> FormatJobOutcome {
        let Some(jobs) = self.stores.format_jobs else {
            return FormatJobOutcome::Outside(OutsideReason::Job);
        };
        if self.stores.job_read_only {
            jobs.borrow()
                .lookup_readonly(self.stores.job_client, scope.tag, raw_command, out);
            return FormatJobOutcome::Ready;
        }
        jobs.borrow_mut().lookup_and_stage(
            self.stores.job_client,
            scope.tag,
            flags,
            raw_command,
            expanded_command,
            self.now_seconds(),
            self.stores.job_directory,
            out,
        );
        FormatJobOutcome::Ready
    }
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn has_terminal_feature(features: TerminalFeatures, name: &[u8]) -> bool {
    let flag = if name.eq_ignore_ascii_case(b"clipboard") {
        TerminalFeatures::CLIPBOARD
    } else if name.eq_ignore_ascii_case(b"extkeys") {
        TerminalFeatures::EXTENDED_KEYS
    } else if name.eq_ignore_ascii_case(b"focus") {
        TerminalFeatures::FOCUS_EVENTS
    } else if name.eq_ignore_ascii_case(b"rgb") {
        TerminalFeatures::RGB
    } else if name.eq_ignore_ascii_case(b"hyperlinks") {
        TerminalFeatures::HYPERLINKS
    } else if name.eq_ignore_ascii_case(b"sync") {
        TerminalFeatures::SYNC_OUTPUT
    } else if name.eq_ignore_ascii_case(b"utf8") {
        TerminalFeatures::UTF8
    } else {
        return false;
    };
    features.contains(flag)
}

fn parse_option_key(input: &[u8]) -> Option<(&[u8], Option<ArrayKeyRef<'_>>)> {
    if input.is_empty() {
        return None;
    }
    let Some(open) = input.iter().position(|&byte| byte == b'[') else {
        return Some((input, None));
    };
    let base = &input[..open];
    if base.is_empty() {
        return None;
    }
    let suffix = &input[open + 1..];
    let close = suffix.iter().position(|&byte| byte == b']')?;
    if close == 0 || close + 1 != suffix.len() {
        return None;
    }
    let key = parse_array_key_ref(&suffix[..close])?;
    Some((base, Some(key)))
}

fn find_option_entry<'a>(
    options: &'a OptionStore,
    scope: FormatScope,
    base: &[u8],
) -> Option<&'a OptionEntry> {
    if let Some(entry) = options.get_only(Node::Server, base) {
        return Some(entry);
    }
    let window_branch = if let Some(pid) = scope.pane
        && options.tree(Node::Pane(OptPaneId(pid.raw()))).is_some()
    {
        options.get(Node::Pane(OptPaneId(pid.raw())), base)
    } else if let Some(wid) = scope.window
        && options.tree(Node::Window(OptWindowId(wid.raw()))).is_some()
    {
        options.get(Node::Window(OptWindowId(wid.raw())), base)
    } else {
        options
            .get_only(Node::GlobalWindow, base)
            .map(|entry| (Node::GlobalWindow, entry))
    };
    if let Some((_, entry)) = window_branch {
        return Some(entry);
    }
    let session_branch = if let Some(sid) = scope.session
        && options
            .tree(Node::Session(OptSessionId(sid.raw())))
            .is_some()
    {
        options.get(Node::Session(OptSessionId(sid.raw())), base)
    } else {
        options
            .get_only(Node::GlobalSession, base)
            .map(|entry| (Node::GlobalSession, entry))
    };
    session_branch.map(|(_, entry)| entry)
}

fn format_scalar_into_bounded(
    scalar: &ScalarValue,
    spec: Option<&'static OptionSpec>,
    numeric_flag: bool,
    var_buf: &mut Vec<u8>,
    max_bytes: usize,
) -> bool {
    let estimated = match scalar {
        ScalarValue::String(bytes) => bytes.len(),
        ScalarValue::Choice(index) => spec
            .and_then(|row| row.choices.get(*index as usize))
            .map_or(0, |text| text.len()),
        ScalarValue::Flag(_) => 3,
        ScalarValue::Number(_) => 24,
        ScalarValue::Key(_) | ScalarValue::Colour(_) => 64,
        ScalarValue::Command(_) => 65_536,
    };
    if var_buf.len().saturating_add(estimated) > max_bytes {
        return false;
    }
    let _ = scalar.format_into(spec, numeric_flag, var_buf);
    var_buf.len() <= max_bytes
}

fn format_entry_into_bounded(
    entry: &OptionEntry,
    key: Option<&ArrayKey>,
    numeric_flag: bool,
    var_buf: &mut Vec<u8>,
    max_bytes: usize,
) -> bool {
    var_buf.clear();
    let spec = entry.spec();
    match &entry.value {
        OptionValue::Scalar(scalar) => {
            format_scalar_into_bounded(scalar, spec, numeric_flag, var_buf, max_bytes)
        }
        OptionValue::Array(items) => {
            if let Some(target_key) = key {
                let Some(item) = items.iter().find(|item| &item.key == target_key) else {
                    return true;
                };
                format_scalar_into_bounded(&item.value, spec, numeric_flag, var_buf, max_bytes)
            } else {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        if var_buf.len() >= max_bytes {
                            var_buf.clear();
                            return false;
                        }
                        var_buf.push(b' ');
                    }
                    if !format_scalar_into_bounded(
                        &item.value,
                        spec,
                        numeric_flag,
                        var_buf,
                        max_bytes,
                    ) {
                        var_buf.clear();
                        return false;
                    }
                }
                true
            }
        }
    }
}

fn format_option_entry<'a>(
    entry: &'a OptionEntry,
    key: Option<ArrayKeyRef<'_>>,
    var_buf: &mut Vec<u8>,
    out: &mut ValueBuf<'_>,
) -> Value<'a> {
    let spec = entry.spec();
    match &entry.value {
        OptionValue::Scalar(scalar) => format_scalar_value(scalar, spec, var_buf, out),
        OptionValue::Array(items) => {
            if let Some(target) = key {
                match entry.array_get_ref(target) {
                    Some(scalar) => format_scalar_value(scalar, spec, var_buf, out),
                    None => Value::Text(b""),
                }
            } else {
                if items.is_empty() {
                    return Value::Text(b"");
                }
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 && !out.push_byte(b' ') {
                        return Value::Buffered;
                    }
                    match &item.value {
                        ScalarValue::String(bytes) => {
                            if !out.push_bytes(bytes) {
                                return Value::Buffered;
                            }
                        }
                        ScalarValue::Choice(index) => {
                            let text = spec
                                .and_then(|row| row.choices.get(*index as usize))
                                .copied()
                                .unwrap_or(b"");
                            if !out.push_bytes(text) {
                                return Value::Buffered;
                            }
                        }
                        ScalarValue::Flag(enabled) => {
                            if !out.push_byte(if *enabled { b'1' } else { b'0' }) {
                                return Value::Buffered;
                            }
                        }
                        ScalarValue::Number(_)
                        | ScalarValue::Key(_)
                        | ScalarValue::Colour(_)
                        | ScalarValue::Command(_) => {
                            var_buf.clear();
                            if !format_scalar_into_bounded(
                                &item.value,
                                spec,
                                true,
                                var_buf,
                                LOOKUP_SCRATCH_BYTES_MAX,
                            ) || !out.push_bytes(var_buf)
                            {
                                return Value::Buffered;
                            }
                        }
                    }
                }
                Value::Buffered
            }
        }
    }
}

fn format_scalar_value<'a>(
    scalar: &'a ScalarValue,
    spec: Option<&'static OptionSpec>,
    var_buf: &mut Vec<u8>,
    out: &mut ValueBuf<'_>,
) -> Value<'a> {
    match scalar {
        ScalarValue::String(bytes) => Value::Text(bytes.as_slice()),
        ScalarValue::Number(number) => Value::Signed(*number),
        ScalarValue::Flag(enabled) => Value::Unsigned(u64::from(*enabled)),
        ScalarValue::Choice(index) => {
            let text = spec
                .and_then(|row| row.choices.get(*index as usize))
                .copied()
                .unwrap_or(b"");
            Value::Text(text)
        }
        ScalarValue::Key(_) | ScalarValue::Colour(_) | ScalarValue::Command(_) => {
            var_buf.clear();
            if format_scalar_into_bounded(scalar, spec, true, var_buf, LOOKUP_SCRATCH_BYTES_MAX) {
                let _ = out.push_bytes(var_buf);
            }
            Value::Buffered
        }
    }
}

fn direct_order(ord: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ord,
        SortDirection::Descending => ord.reverse(),
    }
}

fn push_session_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    sort: SortCriteria,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    stores.state.collect_sessions(&mut scratch.sessions);
    scratch.sorted_sessions.clear();
    for (pos, &sid) in scratch.sessions.iter().enumerate() {
        let ord = u32::try_from(pos).unwrap_or(u32::MAX);
        scratch.sorted_sessions.push((ord, sid));
    }
    if sort.order == Order::Natural {
        if sort.direction == SortDirection::Descending {
            scratch.sorted_sessions.reverse();
        }
    } else {
        crate::small_sort::sort_unstable_by(&mut scratch.sorted_sessions, |&(pa, a), &(pb, b)| {
            let cmp = compare_sessions(stores.state, sort.order, a, b);
            direct_order(cmp, sort.direction).then_with(|| pa.cmp(&pb))
        });
    }
    let client_session = scope
        .client
        .and_then(|cid| stores.state.client(cid).and_then(|c| c.session));
    for &(_, sid) in &scratch.sorted_sessions {
        let row_scope = FormatScope::from_defaults(
            stores.state,
            scope.client,
            Some(sid),
            None,
            None,
            FORMAT_TAG_NONE,
        );
        let kind = if client_session == Some(sid) {
            RowKind::Current
        } else {
            RowKind::Ordinary
        };
        if !sink.push_row(row_scope, kind, 0) {
            return;
        }
    }
}

fn compare_sessions(state: &State, order: Order, a: SessionId, b: SessionId) -> Ordering {
    let sa = state.session(a);
    let sb = state.session(b);
    let primary = match order {
        Order::Index | Order::Creation => a.raw().cmp(&b.raw()),
        Order::Activity => state.session_activity(b).cmp(&state.session_activity(a)),
        Order::Natural | Order::Name | Order::ZIndex => Ordering::Equal,
    };
    primary.then_with(|| {
        let na = sa.map_or(&[][..], |s| s.name);
        let nb = sb.map_or(&[][..], |s| s.name);
        na.cmp(nb)
    })
}

fn push_window_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    sort: SortCriteria,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    let Some(sid) = scope.session else {
        return;
    };
    let Some(session) = stores.state.session(sid) else {
        return;
    };
    stores.state.collect_session_links(sid, &mut scratch.links);
    scratch.sorted_links.clear();
    for (pos, &link) in scratch.links.iter().enumerate() {
        let ord = u32::try_from(pos).unwrap_or(u32::MAX);
        scratch.sorted_links.push((ord, link));
    }
    if matches!(sort.order, Order::Natural | Order::Index) {
        if sort.direction == SortDirection::Descending {
            scratch.sorted_links.reverse();
        }
    } else {
        crate::small_sort::sort_unstable_by(&mut scratch.sorted_links, |&(pa, a), &(pb, b)| {
            let cmp = compare_links(stores.state, sort.order, a, b);
            direct_order(cmp, sort.direction).then_with(|| pa.cmp(&pb))
        });
    }
    for &(_, link) in &scratch.sorted_links {
        let row_scope = FormatScope::from_defaults(
            stores.state,
            scope.client,
            Some(sid),
            Some(link.index),
            None,
            FORMAT_TAG_WINDOW | link.window.raw(),
        );
        let kind = if link.index == session.current_window_index {
            RowKind::Current
        } else {
            RowKind::Ordinary
        };
        if !sink.push_row(row_scope, kind, link.index) {
            return;
        }
        if let Some(tree) = stores
            .options
            .tree(Node::Window(OptWindowId(link.window.raw())))
        {
            for entry in tree.entries() {
                if !entry.name.is_user() {
                    continue;
                }
                if !format_entry_into_bounded(
                    entry,
                    None,
                    true,
                    &mut scratch.var_buf,
                    LOOKUP_SCRATCH_BYTES_MAX,
                ) {
                    return;
                }
                if !sink.push_user_option(entry.name.as_bytes(), &scratch.var_buf) {
                    return;
                }
            }
        }
    }
}

fn compare_links(
    state: &State,
    order: Order,
    a: WindowLinkSnapshot,
    b: WindowLinkSnapshot,
) -> Ordering {
    let primary = match order {
        Order::Creation => a.window.raw().cmp(&b.window.raw()),
        Order::Activity => state
            .window_activity(b.window)
            .cmp(&state.window_activity(a.window)),
        Order::Natural | Order::Index | Order::Name | Order::ZIndex => Ordering::Equal,
    };
    primary.then_with(|| {
        let na = state.window(a.window).map_or(&[][..], |w| w.name);
        let nb = state.window(b.window).map_or(&[][..], |w| w.name);
        na.cmp(nb)
    })
}

fn push_pane_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    sort: SortCriteria,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    let Some(wid) = scope.window else {
        return;
    };
    let Some(window) = stores.state.window(wid) else {
        return;
    };
    stores.state.collect_window_panes(wid, &mut scratch.panes);
    scratch.sorted_panes.clear();
    for (pos, &pid) in scratch.panes.iter().enumerate() {
        let ord = u32::try_from(pos).unwrap_or(u32::MAX);
        scratch.sorted_panes.push((ord, pid));
    }
    if sort.order == Order::Natural {
        if sort.direction == SortDirection::Descending {
            scratch.sorted_panes.reverse();
        }
    } else {
        crate::small_sort::sort_unstable_by(&mut scratch.sorted_panes, |&(pa, a), &(pb, b)| {
            let cmp = compare_panes(stores, wid, sort.order, pa, a, pb, b);
            direct_order(cmp, sort.direction).then_with(|| pa.cmp(&pb))
        });
    }
    for &(_, pid) in &scratch.sorted_panes {
        let row_scope = FormatScope {
            session: scope.session,
            window_index: scope.window_index,
            window: Some(wid),
            pane: Some(pid),
            client: scope.client,
            kind: FormatKind::Pane,
            tag: FORMAT_TAG_PANE | pid.raw(),
            is_root: false,
        };
        let kind = if pid == window.active_pane {
            RowKind::Current
        } else {
            RowKind::Ordinary
        };
        if !sink.push_row(row_scope, kind, 0) {
            return;
        }
    }
}

fn compare_panes(
    stores: StoreRefs<'_>,
    window: WindowId,
    order: Order,
    pos_a: u32,
    a: PaneId,
    pos_b: u32,
    b: PaneId,
) -> Ordering {
    let primary = match order {
        Order::Creation => a.raw().cmp(&b.raw()),
        Order::Index => pos_a.cmp(&pos_b),
        Order::Activity => {
            let ap = stores.state.pane_detail(a).map_or(0, |d| d.active_point);
            let bp = stores.state.pane_detail(b).map_or(0, |d| d.active_point);
            ap.cmp(&bp)
        }
        Order::ZIndex => {
            let za = stores.state.pane_z_index(window, a).unwrap_or(0);
            let zb = stores.state.pane_z_index(window, b).unwrap_or(0);
            za.cmp(&zb)
        }
        Order::Natural | Order::Name => Ordering::Equal,
    };
    primary.then_with(|| {
        let ta = stores.pane_meta(a).map_or(&[][..], |m| m.title.as_slice());
        let tb = stores.pane_meta(b).map_or(&[][..], |m| m.title.as_slice());
        ta.cmp(tb)
    })
}

fn push_client_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    sort: SortCriteria,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    stores.state.collect_clients(&mut scratch.clients);
    scratch.sorted_clients.clear();
    let mut pos = 0u32;
    for &cid in &scratch.clients {
        let attached = stores
            .state
            .client(cid)
            .is_some_and(|client| client.session.is_some())
            && stores.client_store.get(cid).is_some_and(|cs| {
                !cs.flags.intersects(ClientFlags::UNATTACHED_FLAGS)
                    && cs.flags.contains(ClientFlags::ATTACHED)
            });
        if attached {
            scratch.sorted_clients.push((pos, cid));
            pos = pos.saturating_add(1);
        }
    }
    if sort.order == Order::Natural {
        if sort.direction == SortDirection::Descending {
            scratch.sorted_clients.reverse();
        }
    } else {
        crate::small_sort::sort_unstable_by(&mut scratch.sorted_clients, |&(pa, a), &(pb, b)| {
            let cmp = compare_clients(stores.state, sort.order, a, b);
            direct_order(cmp, sort.direction).then_with(|| pa.cmp(&pb))
        });
    }
    for &(_, cid) in &scratch.sorted_clients {
        let row_scope = FormatScope::from_defaults(
            stores.state,
            Some(cid),
            scope.session,
            scope.window_index,
            scope.pane,
            FORMAT_TAG_NONE,
        );
        let kind = if scope.client == Some(cid) {
            RowKind::Current
        } else {
            RowKind::Ordinary
        };
        if !sink.push_row(row_scope, kind, 0) {
            return;
        }
    }
}

fn compare_clients(state: &State, order: Order, a: ClientId, b: ClientId) -> Ordering {
    let ca = state.client(a);
    let cb = state.client(b);
    let primary = match order {
        Order::Activity => {
            let act_a = ca.map(|c| c.activity);
            let act_b = cb.map(|c| c.activity);
            act_b.cmp(&act_a)
        }
        Order::Creation => a.raw().cmp(&b.raw()),
        Order::Natural | Order::Index | Order::Name | Order::ZIndex => Ordering::Equal,
    };
    primary.then_with(|| {
        let na = ca.map_or(&[][..], |c| c.name);
        let nb = cb.map_or(&[][..], |c| c.name);
        na.cmp(nb)
    })
}

fn push_option_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    selected: OptionScope,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    let node = match selected {
        OptionScope::Server => Some(Node::Server),
        OptionScope::GlobalSession => Some(Node::GlobalSession),
        OptionScope::GlobalWindow => Some(Node::GlobalWindow),
        OptionScope::Session => scope
            .session
            .map(|id| Node::Session(OptSessionId(id.raw()))),
        OptionScope::Window => scope.window.map(|id| Node::Window(OptWindowId(id.raw()))),
        OptionScope::Pane => scope.pane.map(|id| Node::Pane(OptPaneId(id.raw()))),
    };
    let Some(tree) = node.and_then(|n| stores.options.tree(n)) else {
        return;
    };
    let row_scope = FormatScope::from_defaults(
        stores.state,
        scope.client,
        scope.session,
        scope.window_index,
        scope.pane,
        scope.tag,
    );
    for entry in tree.entries() {
        let is_array = entry.is_array();
        let items = entry.array_items();
        if !is_array || items.is_empty() {
            if !push_single_option_row(row_scope, entry, None, is_array, is_array, 0, scratch, sink)
            {
                return;
            }
            continue;
        }
        for (idx, item) in items.iter().enumerate() {
            let first = idx == 0;
            let last = idx + 1 == items.len();
            if !push_single_option_row(
                row_scope,
                entry,
                Some(&item.key),
                first,
                last,
                items.len(),
                scratch,
                sink,
            ) {
                return;
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits all option loop locals for one entry or array item"
)]
fn push_single_option_row(
    scope: FormatScope,
    entry: &OptionEntry,
    key: Option<&ArrayKey>,
    array_first: bool,
    array_last: bool,
    array_count: usize,
    scratch: &mut LookupScratch,
    sink: &mut LoopRowSink<'_, FormatScope>,
) -> bool {
    if !sink.push_row(scope, RowKind::Ordinary, 0) {
        return false;
    }
    if !format_entry_into_bounded(
        entry,
        key,
        false,
        &mut scratch.var_buf,
        LOOKUP_SCRATCH_BYTES_MAX,
    ) {
        return false;
    }
    scratch.key_buf.clear();
    if let Some(array_key) = key {
        let key_len = match array_key {
            ArrayKey::Index(_) => 10,
            ArrayKey::Text(bytes) => bytes.len(),
        };
        if key_len > LOOKUP_KEY_BYTES_MAX {
            return false;
        }
        array_key.write_into(&mut scratch.key_buf);
    }
    scratch.count_buf.clear();
    if scratch.count_buf.capacity() < LOOKUP_COUNT_BYTES_MAX {
        scratch.count_buf.reserve(LOOKUP_COUNT_BYTES_MAX);
    }
    push_display(&mut scratch.count_buf, array_count);
    let is_array = entry.is_array();
    let is_hook = entry.spec().is_some_and(|spec| spec.flags.is_hook());
    let is_user = entry.name.is_user();
    let pairs: [(&[u8], &[u8]); 10] = [
        (b"option_name", entry.name.as_bytes()),
        (b"option_value", &scratch.var_buf),
        (b"option_is_array", bool_bytes(is_array)),
        (b"option_array_key", &scratch.key_buf),
        (b"option_array_index", &scratch.key_buf),
        (b"option_array_first", bool_bytes(array_first)),
        (b"option_array_last", bool_bytes(array_last)),
        (b"option_array_count", &scratch.count_buf),
        (b"option_is_hook", bool_bytes(is_hook)),
        (b"option_is_user", bool_bytes(is_user)),
    ];
    for (name, value) in pairs {
        if !sink.push_entry(name, value) {
            return false;
        }
    }
    true
}

fn push_caller_environment_rows(
    environment: &[(Vec<u8>, Vec<u8>)],
    row_scope: FormatScope,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    let mut sorted: Vec<&(Vec<u8>, Vec<u8>)> = environment.iter().collect();
    crate::small_sort::sort_stable_by(&mut sorted, |left, right| left.0.cmp(&right.0));
    for (name, value) in sorted {
        if !sink.push_row(row_scope, RowKind::Ordinary, 0) {
            return;
        }
        let pairs: [(&[u8], &[u8]); 4] = [
            (b"environ_name", name),
            (b"environ_value", value),
            (b"environ_hidden", bool_bytes(false)),
            (b"environ_removed", bool_bytes(false)),
        ];
        for (key, text) in pairs {
            if !sink.push_entry(key, text) {
                return;
            }
        }
    }
}

fn push_environment_rows(
    stores: StoreRefs<'_>,
    scope: FormatScope,
    selected: EnvironmentScope,
    sink: &mut LoopRowSink<'_, FormatScope>,
) {
    let row_scope = FormatScope::from_defaults(
        stores.state,
        scope.client,
        scope.session,
        scope.window_index,
        scope.pane,
        scope.tag,
    );
    let env = match selected {
        EnvironmentScope::Global => Some(stores.environment.global()),
        EnvironmentScope::Session => scope
            .session
            .and_then(|sid| stores.environment.session(SessionKey::new(sid.raw()))),
        EnvironmentScope::Client => {
            push_caller_environment_rows(stores.caller_environment, row_scope, sink);
            None
        }
    };
    let Some(env) = env else {
        return;
    };
    for entry in env.iter() {
        if !sink.push_row(row_scope, RowKind::Ordinary, 0) {
            return;
        }
        let pairs: [(&[u8], &[u8]); 4] = [
            (b"environ_name", entry.name),
            (b"environ_value", entry.value.unwrap_or(b"")),
            (
                b"environ_hidden",
                bool_bytes(entry.visibility == Visibility::Hidden),
            ),
            (b"environ_removed", bool_bytes(entry.value.is_none())),
        ];
        for (name, value) in pairs {
            if !sink.push_entry(name, value) {
                return;
            }
        }
    }
}

const fn bool_bytes(flag: bool) -> &'static [u8] {
    if flag { b"1" } else { b"0" }
}

fn is_utc_tz(raw: &[u8]) -> bool {
    let tz = raw.strip_prefix(b":").unwrap_or(raw);
    UTC_SPELLINGS.contains(&tz)
}

fn parse_time_zone(raw: &[u8]) -> Option<TimeZone<'_>> {
    let tz = raw.strip_prefix(b":").unwrap_or(raw);
    if UTC_SPELLINGS.contains(&tz) {
        return Some(TimeZone::UTC);
    }
    if GMT_SPELLINGS.contains(&tz) {
        return Some(TimeZone {
            offset_seconds: 0,
            abbreviation: b"GMT",
        });
    }
    parse_posix_fixed_tz(tz)
}

fn parse_posix_fixed_tz(tz: &[u8]) -> Option<TimeZone<'_>> {
    let (abbreviation, rest) = if let Some(after_open) = tz.strip_prefix(b"<") {
        let close = after_open.iter().position(|&byte| byte == b'>')?;
        let abbr = &after_open[..close];
        if abbr.len() < 3
            || !abbr
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-')
        {
            return None;
        }
        (abbr, &after_open[close + 1..])
    } else {
        let end = tz
            .iter()
            .position(|&byte| !byte.is_ascii_alphabetic())
            .unwrap_or(tz.len());
        let abbr = &tz[..end];
        if abbr.len() < 3 {
            return None;
        }
        (abbr, &tz[end..])
    };
    let offset_seconds = parse_posix_offset(rest)?;
    Some(TimeZone {
        offset_seconds,
        abbreviation,
    })
}

fn parse_posix_offset(input: &[u8]) -> Option<i64> {
    if input.is_empty() {
        return None;
    }
    let (east, rest) = match input[0] {
        b'-' => (true, &input[1..]),
        b'+' => (false, &input[1..]),
        _ => (false, input),
    };
    let (hours, rest) = parse_two_digit_component(rest)?;
    if hours > TZ_HOURS_MAX {
        return None;
    }
    let (minutes, rest) = if let Some(after) = rest.strip_prefix(b":") {
        let (mins, tail) = parse_two_digit_component(after)?;
        if mins >= 60 {
            return None;
        }
        (mins, tail)
    } else {
        (0, rest)
    };
    let (seconds, rest) = if let Some(after) = rest.strip_prefix(b":") {
        let (secs, tail) = parse_two_digit_component(after)?;
        if secs >= 60 {
            return None;
        }
        (secs, tail)
    } else {
        (0, rest)
    };
    if !rest.is_empty() {
        return None;
    }
    let magnitude = hours
        .checked_mul(3_600)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)?;
    if east {
        Some(magnitude)
    } else {
        magnitude.checked_neg()
    }
}

fn parse_two_digit_component(input: &[u8]) -> Option<(i64, &[u8])> {
    let mut digits = 0usize;
    let mut value = 0i64;
    while digits < 2 && digits < input.len() && input[digits].is_ascii_digit() {
        value = value * 10 + i64::from(input[digits] - b'0');
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    Some((value, &input[digits..]))
}

fn read_option_u32(options: &OptionStore, node: Node, name: &[u8], default: u32) -> u32 {
    options
        .get(node, name)
        .map_or(default, |(_, entry)| match &entry.value {
            OptionValue::Scalar(ScalarValue::Number(value)) => {
                u32::try_from(*value).unwrap_or(default)
            }
            OptionValue::Scalar(ScalarValue::Choice(choice)) => *choice,
            OptionValue::Scalar(ScalarValue::Flag(flag)) => u32::from(*flag),
            OptionValue::Scalar(_) | OptionValue::Array(_) => default,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use multiplexer_format::{ExpandOutcome, Flags, Scratch, Template, expand};
    use multiplexer_lang::{ParseContext, ParseEnv, parse_arguments};
    use multiplexer_options::{OptionsHost, Target as OptTarget};
    use multiplexer_state::{Limits, NewSessionSpec};

    struct TestOptionsHost {
        parse_env: ParseEnv,
    }

    impl OptionsHost for TestOptionsHost {
        fn shell_valid(&self, _path: &[u8]) -> bool {
            true
        }

        fn parse_env_mut(&mut self) -> &mut ParseEnv {
            &mut self.parse_env
        }
    }

    fn run_set_option(options: &mut OptionStore, target: OptTarget, args: &[&[u8]]) {
        let mut env = ParseEnv::new();
        let parsed = parse_arguments(&ParseContext::empty(), &mut env, args)
            .result
            .unwrap();
        let mut host = TestOptionsHost {
            parse_env: ParseEnv::new(),
        };
        let outcome = multiplexer_options::execute(options, &parsed[0], target, &mut host);
        assert!(matches!(
            outcome.result,
            multiplexer_options::CommandResult::Ok { .. }
        ));
    }

    #[test]
    fn parses_utc_gmt_and_fixed_posix_time_zones() {
        assert_eq!(parse_time_zone(b"UTC"), Some(TimeZone::UTC));
        assert_eq!(parse_time_zone(b":Etc/UTC"), Some(TimeZone::UTC));
        assert_eq!(
            parse_time_zone(b"GMT"),
            Some(TimeZone {
                offset_seconds: 0,
                abbreviation: b"GMT",
            })
        );
        assert_eq!(
            parse_time_zone(b"EST5"),
            Some(TimeZone {
                offset_seconds: -18_000,
                abbreviation: b"EST",
            })
        );
        assert_eq!(
            parse_time_zone(b"IST-5:30"),
            Some(TimeZone {
                offset_seconds: 19_800,
                abbreviation: b"IST",
            })
        );
        assert_eq!(
            parse_time_zone(b"<+03>-3"),
            Some(TimeZone {
                offset_seconds: 10_800,
                abbreviation: b"+03",
            })
        );
        assert_eq!(parse_time_zone(b"EST5EDT"), None);
        assert_eq!(parse_time_zone(b"America/New_York"), None);
    }

    fn test_world(session_name: &[u8]) -> (crate::stores::Stores, SessionId, WindowId, PaneId) {
        let limits = Limits {
            sessions: 4,
            windows: 4,
            links: 4,
            panes: 4,
            panes_per_window: 4,
            queue_depth: 8,
        };
        let mut stores =
            crate::stores::Stores::try_new(limits, &crate::stores::EngineStartup::default())
                .unwrap();
        let sid = stores.state.allocate_session_id().unwrap();
        let wid = stores.state.allocate_window_id().unwrap();
        let pid = stores.state.allocate_pane_id().unwrap();
        stores
            .state
            .commit_new_session(NewSessionSpec {
                id: sid,
                name: session_name.to_vec(),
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
        (stores, sid, wid, pid)
    }

    fn store_refs(stores: &crate::stores::Stores) -> StoreRefs<'_> {
        stores.store_refs()
    }

    #[test]
    fn carries_needed_fact_out_of_band_without_colliding_with_value_bytes() {
        let (mut stores, sid, _wid, pid) = test_world(b"work");
        let cid = stores.state.allocate_client_id().unwrap();
        stores
            .state
            .connect_client(cid, b"c0".to_vec(), b"/dev/pts/0".to_vec(), Some(sid), 1000)
            .unwrap();
        let mut next_req = 0_u64;
        let mut output = crate::io::Output::new();
        crate::clients::on_client_connected(
            &mut stores,
            &mut next_req,
            cid,
            crate::io::ClientKind::Terminal,
            Some(sid),
            crate::io::TerminalFeatures::default(),
            crate::clients::AdmittedPeer::ServerOwner,
            1000,
            &mut output,
        );
        let marker_like: Vec<u8> = [0x00, 0xFF, b'F']
            .into_iter()
            .chain(pid.raw().to_le_bytes())
            .chain(*b"cursor_x")
            .collect();
        stores
            .modes
            .reset_client_key_table(cid, &marker_like, 1000, &mut stores.deadlines);
        stores.reconcile();
        let refs = store_refs(&stores);
        let scope =
            FormatScope::from_defaults(&stores.state, None, Some(sid), None, None, FORMAT_TAG_NONE);
        let view = refs.variable_view(scope, FormatTarget::empty(), 1000);
        let mut out = Vec::new();
        view.need_fact(FormatPaneFact::CursorX, &mut out);
        assert!(out.is_empty());
        assert_eq!(
            view.take_needed_fact(),
            Some(NeededFact {
                pane: FormatPaneId::new(pid.raw()),
                fact: FormatPaneFact::CursorX,
            })
        );
        assert_eq!(view.take_needed_fact(), None);

        let target = FormatTarget {
            client: Some(cid),
            ..FormatTarget::from_defaults(&stores.state, Some(sid), Some(0), Some(pid))
        };
        let mut expanded = Vec::new();
        let outcome = stores
            .format
            .borrow_mut()
            .expand_into(
                b"#{client_key_table}",
                stores.store_refs(),
                target,
                0,
                &mut expanded,
            )
            .unwrap();
        assert!(outcome.is_empty());
    }

    #[test]
    fn user_option_scope_chain_and_array_syntax_match_tmux() {
        let (mut stores, sid, wid, pid) = test_world(b"alpha");
        let opt_target = OptTarget {
            session: Some(OptSessionId(sid.raw())),
            window: Some(OptWindowId(wid.raw())),
            pane: Some(OptPaneId(pid.raw())),
        };
        run_set_option(
            &mut stores.options,
            opt_target,
            &[b"set-option", b"@sess", b"from-session"],
        );
        run_set_option(
            &mut stores.options,
            opt_target,
            &[b"set-option", b"-w", b"@win", b"from-window"],
        );
        run_set_option(
            &mut stores.options,
            opt_target,
            &[b"set-option", b"-p", b"@pane", b"from-pane"],
        );
        run_set_option(
            &mut stores.options,
            opt_target,
            &[b"set-option", b"@shadow", b"session-val"],
        );
        run_set_option(
            &mut stores.options,
            opt_target,
            &[b"set-option", b"-p", b"@shadow", b"pane-val"],
        );
        run_set_option(
            &mut stores.options,
            opt_target,
            &[
                b"set-option",
                b"@fmt",
                b"s=#{session_name},w=#{window_name}",
            ],
        );

        let refs = store_refs(&stores);
        let scratch_cell = RefCell::new(LookupScratch::new());
        let lookup = EngineLookup::new(
            refs,
            Some(sid),
            FormatTarget::empty(),
            &[],
            &[],
            1_700_000_000_000,
            &scratch_cell,
        );
        let scope =
            FormatScope::from_defaults(&stores.state, None, Some(sid), None, None, FORMAT_TAG_NONE);
        let tpl = Template::compile(
            b"#{@pane}|#{@win}|#{@sess}|#{@shadow}|#{@sess[0]}|#{@sess[999999999999]}|#{E:@fmt}",
        )
        .unwrap();
        let mut scratch = Scratch::new();
        let mut out = Vec::new();
        let outcome = expand(&tpl, &lookup, scope, Flags::PLAIN, &mut scratch, &mut out).unwrap();
        assert!(matches!(outcome, ExpandOutcome::Done(_)));
        assert_eq!(
            out,
            b"from-pane|from-window|from-session|pane-val|from-session||s=alpha,w=main"
        );
    }
}
