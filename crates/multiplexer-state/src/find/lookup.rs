use multiplexer_text::glob;

use crate::{
    ids::{
        ClientId, ClientSlot, LinkSlot, PaneId, PaneSlot, SessionId, SessionSlot, WindowId,
        WindowSlot,
    },
    limits::WINDOW_INDEX_MAX,
    state::{ClientRecord, LinkRef, PaneFlags, State},
};

use super::{
    FindContext, FindFix, FindFixes, FindFlags, FindLimitError, FindOutcome, FindResolution,
    FindState, FindType, GLOB_STEPS_MAX, MouseTarget,
    geometry::{Direction, resolve_neighbor_slot, resolve_position_slot},
};

const WINDOW_ALIASES: [(&[u8], &[u8]); 5] = [
    (b"{start}", b"^"),
    (b"{last}", b"!"),
    (b"{end}", b"$"),
    (b"{next}", b"+"),
    (b"{previous}", b"-"),
];

const PANE_ALIASES: [(&[u8], &[u8]); 11] = [
    (b"{last}", b"!"),
    (b"{next}", b"+"),
    (b"{previous}", b"-"),
    (b"{top}", b"top"),
    (b"{bottom}", b"bottom"),
    (b"{left}", b"left"),
    (b"{right}", b"right"),
    (b"{top-left}", b"top-left"),
    (b"{top-right}", b"top-right"),
    (b"{bottom-left}", b"bottom-left"),
    (b"{bottom-right}", b"bottom-right"),
];

const PANE_DIRECTIONS: [(&[u8], Direction); 4] = [
    (b"{up-of}", Direction::Up),
    (b"{down-of}", Direction::Down),
    (b"{left-of}", Direction::Left),
    (b"{right-of}", Direction::Right),
];

enum Matches<T> {
    Zero,
    One(T),
    Many(T),
}

struct Eval<'a> {
    state: &'a State,
    current: FindState,
    flags: FindFlags,
}

struct Parts<'a> {
    session: Option<&'a [u8]>,
    window: Option<&'a [u8]>,
    pane: Option<&'a [u8]>,
    window_only: bool,
    pane_only: bool,
}

pub(crate) fn resolve_impl(
    state: &State,
    context: &FindContext,
    mouse: Option<MouseTarget>,
    target: Option<&[u8]>,
    find_type: FindType,
    flags: FindFlags,
) -> Result<FindResolution, FindLimitError> {
    let mut fixes = FindFixes::empty();
    let Some(current) = select_current(state, context, flags) else {
        return Ok(FindResolution {
            outcome: FindOutcome::Failed {
                message: b"no current target".to_vec(),
                reported: !flags.is_silent(),
                state: FindState::empty(),
            },
            fixes,
        });
    };
    if !valid_state(state, &current) {
        return Ok(FindResolution {
            outcome: FindOutcome::Fatal,
            fixes,
        });
    }
    let eval = Eval {
        state,
        current,
        flags,
    };
    let mut budget = glob::WorkBudget::new(GLOB_STEPS_MAX);
    let outcome = resolve_with_current(
        &eval,
        context,
        mouse,
        target,
        find_type,
        &mut fixes,
        &mut budget,
    )?;
    Ok(FindResolution { outcome, fixes })
}

pub(crate) fn resolve_from_mouse(state: &State, mouse: MouseTarget) -> Option<FindState> {
    resolve_mouse_pane(state, mouse)
}

pub(crate) fn valid_state(state: &State, fs: &FindState) -> bool {
    let (Some(sid), Some(link_ref), Some(wid), Some(pid)) =
        (fs.session, fs.link, fs.window, fs.pane)
    else {
        return false;
    };
    if link_ref.session != sid {
        return false;
    }
    let Some(session_slot) = state.find_session_slot_by_id(sid) else {
        return false;
    };
    let Some(link_slot) = state.find_link_in_session(session_slot, link_ref.index) else {
        return false;
    };
    let window_slot = state.link_record(link_slot).window;
    if state.window_record(window_slot).id != wid {
        return false;
    }
    state.find_pane_in_window(window_slot, pid).is_some()
}

pub(crate) fn from_session_slot(state: &State, session_slot: SessionSlot) -> FindState {
    state_from_current_slot(state, session_slot, -1)
}

pub(crate) fn from_client(
    state: &State,
    client: Option<ClientId>,
    flags: FindFlags,
) -> Option<FindState> {
    from_caller(state, client, None, flags)
}

pub(crate) fn from_caller(
    state: &State,
    client: Option<ClientId>,
    caller_pane: Option<PaneId>,
    flags: FindFlags,
) -> Option<FindState> {
    let (session_slot, index) = client_default(state, client, caller_pane, flags)?;
    Some(state_from_current_slot(state, session_slot, index))
}

pub(crate) fn from_window(state: &State, window: WindowId) -> Option<FindState> {
    let window_slot = state.find_window_slot_by_id(window)?;
    let session_slot = best_session_with_window(state, false, window_slot)?;
    let link_slot = state.best_link_to_window(session_slot, window_slot)?;
    let session = state.session_record(session_slot);
    let link = state.link_record(link_slot);
    let active_pane = state
        .pane_record(state.window_record(window_slot).active_pane)
        .id;
    Some(FindState {
        session: Some(session.id),
        link: Some(LinkRef {
            session: session.id,
            index: link.index,
        }),
        window: Some(window),
        pane: Some(active_pane),
        index: i32::try_from(link.index).expect("link index fits in i32"),
    })
}

pub(crate) fn find_client(
    state: &State,
    context: &FindContext,
    target: Option<&[u8]>,
) -> Option<ClientId> {
    let slot = find_client_slot(state, context, target)?;
    Some(state.client_record(slot).id)
}

pub(crate) fn strtonum(text: &[u8], low: i64, high: i64) -> Option<i64> {
    let start = text
        .iter()
        .position(|&byte| !(byte == b' ' || (9..=13).contains(&byte)))?;
    let trimmed = &text[start..];
    let (negative, digits) = if let Some(rest) = trimmed.strip_prefix(b"-") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix(b"+") {
        (false, rest)
    } else {
        (false, trimmed)
    };
    if digits.is_empty() {
        return None;
    }
    let limit = if negative {
        9_223_372_036_854_775_808_u64
    } else {
        9_223_372_036_854_775_807_u64
    };
    let mut magnitude = 0_u64;
    for &byte in digits {
        if !byte.is_ascii_digit() {
            return None;
        }
        magnitude = magnitude
            .checked_mul(10)?
            .checked_add(u64::from(byte - b'0'))?;
        if magnitude > limit {
            return None;
        }
    }
    let value = if negative {
        if magnitude == 9_223_372_036_854_775_808_u64 {
            i64::MIN
        } else {
            -i64::try_from(magnitude).ok()?
        }
    } else {
        i64::try_from(magnitude).ok()?
    };
    (low <= value && value <= high).then_some(value)
}

fn select_current(state: &State, context: &FindContext, flags: FindFlags) -> Option<FindState> {
    if flags.contains(FindFlags::DEFAULT_MARKED)
        && let Some(marked) = marked_find_state(state)
    {
        return Some(marked);
    }
    if valid_state(state, &context.current) {
        return Some(context.current);
    }
    from_caller(state, context.client, context.caller_pane, flags)
}

fn marked_find_state(state: &State) -> Option<FindState> {
    let mark = state.marked?;
    let sid = state.session_record(mark.session).id;
    let index = state.link_record(mark.link).index;
    let wid = state.window_record(mark.window).id;
    let pid = state.pane_record(mark.pane).id;
    let fs = FindState {
        session: Some(sid),
        link: Some(LinkRef {
            session: sid,
            index,
        }),
        window: Some(wid),
        pane: Some(pid),
        index: -1,
    };
    valid_state(state, &fs).then_some(fs)
}

fn state_from_current_slot(state: &State, session_slot: SessionSlot, index: i32) -> FindState {
    let session = state.session_record(session_slot);
    let link = state.link_record(session.current_link);
    let window = state.window_record(link.window);
    let pane = state.pane_record(window.active_pane);
    FindState {
        session: Some(session.id),
        link: Some(LinkRef {
            session: session.id,
            index: link.index,
        }),
        window: Some(window.id),
        pane: Some(pane.id),
        index,
    }
}

fn default_session(state: &State, flags: FindFlags) -> Option<(SessionSlot, i32)> {
    let prefer_unattached = flags.contains(FindFlags::PREFER_UNATTACHED);
    let session_slot = state.best_session_slot(prefer_unattached, |_| true)?;
    let link = state.link_record(state.session_record(session_slot).current_link);
    let index = i32::try_from(link.index).expect("link index fits in i32");
    Some((session_slot, index))
}

fn client_default(
    state: &State,
    client: Option<ClientId>,
    caller_pane: Option<PaneId>,
    flags: FindFlags,
) -> Option<(SessionSlot, i32)> {
    let window_slot = match client.and_then(|id| state.find_client_slot_by_id(id)) {
        Some(client_slot) => {
            let record = state.client_record(client_slot);
            if let Some(session_slot) = record.session {
                return Some((session_slot, -1));
            }
            inside_pane(state, record).map(|(window_slot, _)| window_slot)
        }
        None => caller_pane_window(state, caller_pane),
    };
    window_slot
        .and_then(|window_slot| session_with_window(state, flags, window_slot))
        .or_else(|| default_session(state, flags))
}

fn caller_pane_window(state: &State, caller_pane: Option<PaneId>) -> Option<WindowSlot> {
    let pane_slot = state.find_pane_slot_by_id(caller_pane?)?;
    Some(state.pane_record(pane_slot).window)
}

fn session_with_window(
    state: &State,
    flags: FindFlags,
    window_slot: WindowSlot,
) -> Option<(SessionSlot, i32)> {
    let prefer_unattached = flags.contains(FindFlags::PREFER_UNATTACHED);
    let session_slot = best_session_with_window(state, prefer_unattached, window_slot)?;
    let link_slot = state.best_link_to_window(session_slot, window_slot)?;
    let index = i32::try_from(state.link_record(link_slot).index).expect("link index fits in i32");
    Some((session_slot, index))
}

fn inside_pane(state: &State, client: &ClientRecord) -> Option<(WindowSlot, PaneSlot)> {
    if !client.tty.is_empty() {
        let mut best_tty: Option<(PaneId, WindowSlot, PaneSlot)> = None;
        for (index, pane) in state.panes.iter_live() {
            if !pane.flags.contains(PaneFlags::HAS_PTY) || pane.tty != client.tty {
                continue;
            }
            let better = match best_tty {
                None => true,
                Some((best_id, _, _)) => pane.id < best_id,
            };
            if better {
                best_tty = Some((pane.id, pane.window, PaneSlot::from_index(index)));
            }
        }
        if let Some((_, window_slot, pane_slot)) = best_tty {
            return Some((window_slot, pane_slot));
        }
    }
    let tmux_pane = client.tmux_pane.as_deref()?;
    let pane_slot = pane_by_id_text(state, tmux_pane)?;
    Some((state.pane_record(pane_slot).window, pane_slot))
}

fn best_session_with_window(
    state: &State,
    prefer_unattached: bool,
    window_slot: WindowSlot,
) -> Option<SessionSlot> {
    let mut best: Option<SessionSlot> = None;
    let mut cursor = state.window_record(window_slot).first_link;
    while let Some(link_slot) = cursor {
        let link = state.link_record(link_slot);
        let session_slot = link.session;
        if best != Some(session_slot) {
            let candidate = state.session_record(session_slot);
            let better = match best {
                None => true,
                Some(best_slot) => {
                    let current = state.session_record(best_slot);
                    crate::state::session_is_better(candidate, current, prefer_unattached)
                        || (!crate::state::session_is_better(current, candidate, prefer_unattached)
                            && candidate.name.as_slice() < current.name.as_slice())
                }
            };
            if better {
                best = Some(session_slot);
            }
        }
        cursor = link.next_in_window;
    }
    best
}

fn best_client_slot(state: &State, session_slot: SessionSlot) -> Option<ClientSlot> {
    let session = state.session_record(session_slot);
    let mut best: Option<ClientSlot> = None;
    for &slot in &state.client_order {
        let candidate = state.client_record(slot);
        if candidate.session.is_none() {
            continue;
        }
        if session.attached != 0 && candidate.session != Some(session_slot) {
            continue;
        }
        let better = match best {
            None => true,
            Some(best_slot) => candidate
                .activity
                .is_newer_than(state.client_record(best_slot).activity),
        };
        if better {
            best = Some(slot);
        }
    }
    best
}

fn current_client_slot(state: &State, context: &FindContext) -> Option<ClientSlot> {
    let window_slot = match context
        .client
        .and_then(|id| state.find_client_slot_by_id(id))
    {
        Some(client_slot) => {
            let client = state.client_record(client_slot);
            if client.session.is_some() {
                return Some(client_slot);
            }
            inside_pane(state, client).map(|(window_slot, _)| window_slot)
        }
        None => caller_pane_window(state, context.caller_pane),
    };
    let session_slot = match window_slot {
        Some(window_slot) => best_session_with_window(state, false, window_slot)?,
        None => state.best_session_slot(false, |_| true)?,
    };
    best_client_slot(state, session_slot)
}

fn find_client_slot(
    state: &State,
    context: &FindContext,
    target: Option<&[u8]>,
) -> Option<ClientSlot> {
    let Some(text) = target else {
        return current_client_slot(state, context);
    };
    let name = text.strip_suffix(b":").unwrap_or(text);
    for &slot in &state.client_order {
        let client = state.client_record(slot);
        if client_matches(name, client) {
            return Some(slot);
        }
    }
    None
}

fn client_matches(target: &[u8], client: &ClientRecord) -> bool {
    if client.session.is_none() {
        return false;
    }
    if target == client.name.as_slice() {
        return true;
    }
    if client.tty.is_empty() {
        return false;
    }
    if target == client.tty.as_slice() {
        return true;
    }
    client
        .tty
        .strip_prefix(b"/dev/")
        .is_some_and(|short| target == short)
}

fn resolve_with_current(
    eval: &Eval<'_>,
    context: &FindContext,
    mouse: Option<MouseTarget>,
    target: Option<&[u8]>,
    find_type: FindType,
    fixes: &mut FindFixes,
    budget: &mut glob::WorkBudget,
) -> Result<FindOutcome, FindLimitError> {
    let text = target.unwrap_or(b"");
    if text.is_empty() {
        return Ok(FindOutcome::Found(default_target(eval)));
    }
    if matches!(text, b"@" | b"{active}" | b"{current}") {
        return Ok(resolve_active_client_target(eval.state, context, fixes));
    }
    if matches!(text, b"=" | b"{mouse}") {
        return Ok(resolve_mouse_target(
            eval.state, eval.flags, mouse, find_type,
        ));
    }
    if matches!(text, b"~" | b"{marked}") {
        return Ok(match marked_find_state(eval.state) {
            Some(marked) => FindOutcome::Found(marked),
            None => failed_diagnostic(eval.flags, b"no marked target".to_vec(), FindState::empty()),
        });
    }
    let raw_parts = split_target(text, find_type);
    let exact_session = raw_parts.session.is_some_and(|s| s.starts_with(b"="));
    let exact_window = raw_parts.window.is_some_and(|w| w.starts_with(b"="));
    let mut flags = eval.flags;
    if exact_session {
        flags = flags.union(FindFlags::EXACT_SESSION);
    }
    if exact_window {
        flags = flags.union(FindFlags::EXACT_WINDOW);
    }
    let next_eval = Eval {
        state: eval.state,
        current: eval.current,
        flags,
    };
    let parts = Parts {
        session: prepare_part(raw_parts.session, exact_session, &[]),
        window: prepare_part(raw_parts.window, exact_window, &WINDOW_ALIASES),
        pane: prepare_part(raw_parts.pane, false, &PANE_ALIASES),
        window_only: raw_parts.window_only,
        pane_only: raw_parts.pane_only,
    };
    resolve_parts(&next_eval, &parts, fixes, budget)
}

fn resolve_mouse_window(
    state: &State,
    mouse: MouseTarget,
) -> (Option<SessionSlot>, Option<LinkSlot>) {
    let Some(sid) = mouse.session else {
        return (None, None);
    };
    let Some(session_slot) = state.find_session_slot_by_id(sid) else {
        return (None, None);
    };
    let link = match mouse.window {
        None => Some(state.session_record(session_slot).current_link),
        Some(wid) => {
            let Some(window_slot) = state.find_window_slot_by_id(wid) else {
                return (None, None);
            };
            state.find_first_link_for_window(session_slot, window_slot)
        }
    };
    (Some(session_slot), link)
}

fn resolve_mouse_pane(state: &State, mouse: MouseTarget) -> Option<FindState> {
    let (Some(session_slot), Some(link_slot)) = resolve_mouse_window(state, mouse) else {
        return None;
    };
    let link = state.link_record(link_slot);
    let window_slot = link.window;
    let window = state.window_record(window_slot);
    let pane_slot = match mouse.pane {
        None => window.active_pane,
        Some(pid) => state.find_pane_in_window(window_slot, pid)?,
    };
    if let Some(modal_slot) = window.modal_pane
        && modal_slot != pane_slot
    {
        return None;
    }
    let session = state.session_record(session_slot);
    let pane = state.pane_record(pane_slot);
    Some(FindState {
        session: Some(session.id),
        link: Some(LinkRef {
            session: session.id,
            index: link.index,
        }),
        window: Some(window.id),
        pane: Some(pane.id),
        index: -1,
    })
}

fn resolve_mouse_target(
    state: &State,
    flags: FindFlags,
    mouse: Option<MouseTarget>,
    find_type: FindType,
) -> FindOutcome {
    let Some(mouse) = mouse else {
        return failed_diagnostic(flags, b"no mouse target".to_vec(), FindState::empty());
    };
    if find_type == FindType::Pane
        && let Some(found) = resolve_mouse_pane(state, mouse)
    {
        return FindOutcome::Found(found);
    }
    let (session_opt, link_opt) = resolve_mouse_window(state, mouse);
    let link_opt = link_opt.or_else(|| session_opt.map(|s| state.session_record(s).current_link));
    if let (Some(session_slot), Some(link_slot)) = (session_opt, link_opt) {
        let session = state.session_record(session_slot);
        let link = state.link_record(link_slot);
        let window = state.window_record(link.window);
        let pane = state.pane_record(window.active_pane);
        return FindOutcome::Found(FindState {
            session: Some(session.id),
            link: Some(LinkRef {
                session: session.id,
                index: link.index,
            }),
            window: Some(window.id),
            pane: Some(pane.id),
            index: -1,
        });
    }
    failed_diagnostic(flags, b"no mouse target".to_vec(), FindState::empty())
}

fn resolve_active_client_target(
    state: &State,
    context: &FindContext,
    fixes: &mut FindFixes,
) -> FindOutcome {
    let attached_session = context
        .client
        .and_then(|id| state.find_client_slot_by_id(id))
        .and_then(|slot| state.client_record(slot).session);
    let Some(session_slot) = attached_session else {
        return FindOutcome::Failed {
            message: b"no current client".to_vec(),
            reported: true,
            state: FindState::empty(),
        };
    };
    fixes.push(FindFix::ActiveSessionUnset);
    FindOutcome::Found(from_session_slot(state, session_slot))
}

fn default_target(eval: &Eval<'_>) -> FindState {
    if eval.flags.contains(FindFlags::WINDOW_INDEX) {
        FindState {
            index: -1,
            ..eval.current
        }
    } else {
        eval.current
    }
}

fn split_target(text: &[u8], find_type: FindType) -> Parts<'_> {
    if let Some((session, tail)) = split_first(text, b':') {
        let (window, pane) = split_first(tail, b'.').map_or((tail, None), |(w, p)| (w, Some(p)));
        return Parts {
            session: Some(session),
            window: Some(window),
            pane,
            window_only: true,
            pane_only: pane.is_some(),
        };
    }
    if let Some((window, pane)) = split_first(text, b'.') {
        return Parts {
            session: None,
            window: Some(window),
            pane: Some(pane),
            window_only: false,
            pane_only: true,
        };
    }
    if text.starts_with(b"$") {
        return Parts {
            session: Some(text),
            window: None,
            pane: None,
            window_only: false,
            pane_only: false,
        };
    }
    if text.starts_with(b"@") {
        return Parts {
            session: None,
            window: Some(text),
            pane: None,
            window_only: false,
            pane_only: false,
        };
    }
    if text.starts_with(b"%") {
        return Parts {
            session: None,
            window: None,
            pane: Some(text),
            window_only: false,
            pane_only: false,
        };
    }
    match find_type {
        FindType::Session => Parts {
            session: Some(text),
            window: None,
            pane: None,
            window_only: false,
            pane_only: false,
        },
        FindType::Window => Parts {
            session: None,
            window: Some(text),
            pane: None,
            window_only: false,
            pane_only: false,
        },
        FindType::Pane => Parts {
            session: None,
            window: None,
            pane: Some(text),
            window_only: false,
            pane_only: false,
        },
    }
}

fn split_first(text: &[u8], delimiter: u8) -> Option<(&[u8], &[u8])> {
    let pos = text.iter().position(|&byte| byte == delimiter)?;
    Some((&text[..pos], &text[pos + 1..]))
}

fn prepare_part<'a>(
    part: Option<&'a [u8]>,
    strip_exact: bool,
    aliases: &'static [(&'static [u8], &'static [u8])],
) -> Option<&'a [u8]> {
    let text = part?;
    let trimmed = if strip_exact { &text[1..] } else { text };
    if trimmed.is_empty() {
        return None;
    }
    for &(key, replacement) in aliases {
        if trimmed == key {
            return Some(replacement);
        }
    }
    Some(trimmed)
}

fn resolve_parts(
    eval: &Eval<'_>,
    parts: &Parts<'_>,
    fixes: &mut FindFixes,
    budget: &mut glob::WorkBudget,
) -> Result<FindOutcome, FindLimitError> {
    if parts.pane.is_some() && eval.flags.contains(FindFlags::WINDOW_INDEX) {
        return Ok(failed_diagnostic(
            eval.flags,
            b"can't specify pane here".to_vec(),
            FindState::empty(),
        ));
    }
    let mut fs = FindState::empty();
    if let Some(session_text) = parts.session {
        match get_session(eval, fs, session_text, budget)? {
            Ok(next) => fs = next,
            Err(partial) => {
                return Ok(failed_prefixed(
                    eval.flags,
                    b"can't find session: ",
                    session_text,
                    partial,
                ));
            }
        }
    }
    if let Some(window_text) = parts.window {
        let trial = if parts.session.is_some() {
            get_window_in_session(eval, fs, window_text, budget)?
        } else {
            get_window(eval, fs, window_text, parts.window_only, budget)?
        };
        match trial {
            Ok(next) => fs = next,
            Err(partial) => {
                return Ok(failed_prefixed(
                    eval.flags,
                    b"can't find window: ",
                    window_text,
                    partial,
                ));
            }
        }
    }
    if let Some(pane_text) = parts.pane {
        let trial = if parts.window.is_some() {
            Ok(get_pane_in_window(eval, fs, pane_text, fixes))
        } else if parts.session.is_some() {
            Ok(get_pane_in_session(eval, fs, pane_text, fixes))
        } else {
            get_pane(eval, fs, pane_text, parts.pane_only, fixes, budget)
        }?;
        return Ok(match trial {
            Ok(found) => FindOutcome::Found(found),
            Err(partial) => failed_prefixed(eval.flags, b"can't find pane: ", pane_text, partial),
        });
    }
    Ok(FindOutcome::Found(finish_without_pane(eval, parts, fs)))
}

fn finish_without_pane(eval: &Eval<'_>, parts: &Parts<'_>, fs: FindState) -> FindState {
    if parts.window.is_some() {
        return if fs.link.is_some() {
            use_active_pane(eval.state, fs)
        } else {
            fs
        };
    }
    if let Some(sid) = fs.session
        && let Some(session_slot) = eval.state.find_session_slot_by_id(sid)
    {
        return from_session_slot(eval.state, session_slot);
    }
    default_target(eval)
}

fn get_session(
    eval: &Eval<'_>,
    mut fs: FindState,
    text: &[u8],
    budget: &mut glob::WorkBudget,
) -> Result<Result<FindState, FindState>, FindLimitError> {
    if text.starts_with(b"$") {
        let found = session_by_id_text(eval.state, text);
        fs.session = found.map(|slot| eval.state.session_record(slot).id);
        return Ok(if found.is_some() { Ok(fs) } else { Err(fs) });
    }
    let exact = eval.state.find_session_slot_by_name(text).or_else(|| {
        let client_slot = find_client_slot(eval.state, &FindContext::empty(), Some(text))?;
        eval.state.client_record(client_slot).session
    });
    if let Some(slot) = exact {
        fs.session = Some(eval.state.session_record(slot).id);
        return Ok(Ok(fs));
    }
    fs.session = None;
    if eval.flags.contains(FindFlags::EXACT_SESSION) {
        return Ok(Err(fs));
    }
    match scan_sessions_prefix(eval.state, text) {
        Matches::One(slot) => {
            fs.session = Some(eval.state.session_record(slot).id);
            return Ok(Ok(fs));
        }
        Matches::Many(_) => return Ok(Err(fs)),
        Matches::Zero => {}
    }
    match scan_sessions_glob(eval.state, text, budget)? {
        Matches::One(slot) => {
            fs.session = Some(eval.state.session_record(slot).id);
            Ok(Ok(fs))
        }
        Matches::Zero | Matches::Many(_) => Ok(Err(fs)),
    }
}

fn scan_sessions_prefix(state: &State, text: &[u8]) -> Matches<SessionSlot> {
    let mut first = None;
    for &slot in &state.session_order {
        if state.session_record(slot).name.starts_with(text) {
            if let Some(prev) = first {
                return Matches::Many(prev);
            }
            first = Some(slot);
        }
    }
    match first {
        Some(slot) => Matches::One(slot),
        None => Matches::Zero,
    }
}

fn scan_sessions_glob(
    state: &State,
    pattern: &[u8],
    budget: &mut glob::WorkBudget,
) -> Result<Matches<SessionSlot>, FindLimitError> {
    let mut first = None;
    for &slot in &state.session_order {
        let matched = glob::matches_budget(pattern, &state.session_record(slot).name, budget)
            .map_err(FindLimitError::from_match_error)?;
        if matched {
            if let Some(prev) = first {
                return Ok(Matches::Many(prev));
            }
            first = Some(slot);
        }
    }
    Ok(match first {
        Some(slot) => Matches::One(slot),
        None => Matches::Zero,
    })
}

fn get_window(
    eval: &Eval<'_>,
    mut fs: FindState,
    text: &[u8],
    only: bool,
    budget: &mut glob::WorkBudget,
) -> Result<Result<FindState, FindState>, FindLimitError> {
    if text.starts_with(b"@") {
        let found = window_by_id_text(eval.state, text);
        fs.window = found.map(|slot| eval.state.window_record(slot).id);
        let Some(window_slot) = found else {
            return Ok(Err(fs));
        };
        return Ok(best_host(eval, fs, window_slot));
    }
    fs.session = eval.current.session;
    match get_window_in_session(eval, fs, text, budget)? {
        Ok(found) => Ok(Ok(found)),
        Err(partial) => {
            if only {
                return Ok(Err(partial));
            }
            let next = match get_session(eval, partial, text, budget)? {
                Ok(found) => found,
                Err(failed) => return Ok(Err(failed)),
            };
            let Some(session_slot) = next
                .session
                .and_then(|sid| eval.state.find_session_slot_by_id(sid))
            else {
                return Ok(Err(next));
            };
            let mut resolved = use_current_link(eval.state, next, session_slot);
            if !eval.flags.contains(FindFlags::WINDOW_INDEX) {
                let link = eval
                    .state
                    .link_record(eval.state.session_record(session_slot).current_link);
                resolved.index = i32::try_from(link.index).expect("link index fits in i32");
            }
            Ok(Ok(resolved))
        }
    }
}

fn get_window_in_session(
    eval: &Eval<'_>,
    fs: FindState,
    text: &[u8],
    budget: &mut glob::WorkBudget,
) -> Result<Result<FindState, FindState>, FindLimitError> {
    let Some(session_slot) = fs
        .session
        .and_then(|sid| eval.state.find_session_slot_by_id(sid))
    else {
        return Ok(Err(fs));
    };
    let mut fs = use_current_link(eval.state, fs, session_slot);
    if text.starts_with(b"@") {
        let found = window_by_id_text(eval.state, text);
        fs.window = found.map(|slot| eval.state.window_record(slot).id);
        let Some(window_slot) = found else {
            return Ok(Err(fs));
        };
        if eval
            .state
            .find_first_link_for_window(session_slot, window_slot)
            .is_none()
        {
            return Ok(Err(fs));
        }
        return Ok(best_link(eval.state, fs, session_slot, window_slot));
    }
    let exact = eval.flags.contains(FindFlags::EXACT_WINDOW);
    if !exact && starts_offset(text) {
        return Ok(resolve_window_offset(eval, fs, session_slot, text));
    }
    if !exact && let Some(special) = resolve_window_special(eval.state, fs, session_slot, text) {
        return Ok(special);
    }
    if !starts_offset(text)
        && let Some(idx) = strtonum(text, 0, i64::from(WINDOW_INDEX_MAX))
    {
        let idx_u32 = u32::try_from(idx).expect("window index bounded to 0..=INT_MAX");
        if let Some(link_slot) = eval.state.find_link_in_session(session_slot, idx_u32) {
            return Ok(Ok(select_link(eval.state, fs, session_slot, link_slot)));
        }
        if eval.flags.contains(FindFlags::WINDOW_INDEX) {
            fs.link = None;
            fs.index = i32::try_from(idx).expect("window index bounded to 0..=INT_MAX");
            return Ok(Ok(fs));
        }
    }
    window_names(eval, fs, session_slot, text, budget)
}

fn resolve_window_offset(
    eval: &Eval<'_>,
    mut fs: FindState,
    session_slot: SessionSlot,
    text: &[u8],
) -> Result<FindState, FindState> {
    let Some(delta) = parse_offset(text) else {
        return Err(fs);
    };
    let session = eval.state.session_record(session_slot);
    let current_link = session.current_link;
    if eval.flags.contains(FindFlags::WINDOW_INDEX) {
        let cur_index = i64::from(eval.state.link_record(current_link).index);
        let target_index = cur_index + delta;
        if !(0..=i64::from(WINDOW_INDEX_MAX)).contains(&target_index) {
            return Err(fs);
        }
        fs.index = i32::try_from(target_index).expect("offset index bounded to 0..=INT_MAX");
        return Ok(fs);
    }
    let selected = cycle_session_links(eval.state, session_slot, current_link, delta);
    Ok(select_link(eval.state, fs, session_slot, selected))
}

fn resolve_window_special(
    state: &State,
    fs: FindState,
    session_slot: SessionSlot,
    text: &[u8],
) -> Option<Result<FindState, FindState>> {
    let session = state.session_record(session_slot);
    if text == b"!" {
        return Some(try_link(
            state,
            fs,
            session_slot,
            session.last_links.first().copied(),
        ));
    }
    if text == b"^" {
        return Some(try_link(state, fs, session_slot, session.first_link));
    }
    if text == b"$" {
        return Some(try_link(
            state,
            fs,
            session_slot,
            last_link_in_session(state, session_slot),
        ));
    }
    None
}

fn window_names(
    eval: &Eval<'_>,
    fs: FindState,
    session_slot: SessionSlot,
    text: &[u8],
    budget: &mut glob::WorkBudget,
) -> Result<Result<FindState, FindState>, FindLimitError> {
    let exact_match = scan_window_links_exact(eval.state, session_slot, text);
    let matched = match exact_match {
        Matches::Zero => {
            if eval.flags.contains(FindFlags::EXACT_WINDOW) {
                Matches::Zero
            } else {
                match scan_window_links_prefix(eval.state, session_slot, text) {
                    Matches::Zero => {
                        scan_window_links_glob(eval.state, session_slot, text, budget)?
                    }
                    nonempty => nonempty,
                }
            }
        }
        nonempty => nonempty,
    };
    Ok(match matched {
        Matches::Zero => Err(set_link(eval.state, fs, session_slot, None)),
        Matches::One(link_slot) => Ok(select_link(eval.state, fs, session_slot, link_slot)),
        Matches::Many(first_slot) => Err(set_link(eval.state, fs, session_slot, Some(first_slot))),
    })
}

fn scan_window_links_exact(
    state: &State,
    session_slot: SessionSlot,
    text: &[u8],
) -> Matches<LinkSlot> {
    let mut first = None;
    let mut cursor = state.session_record(session_slot).first_link;
    while let Some(link_slot) = cursor {
        let link = state.link_record(link_slot);
        if state.window_record(link.window).name.as_slice() == text {
            if let Some(prev) = first {
                return Matches::Many(prev);
            }
            first = Some(link_slot);
        }
        cursor = link.next_in_session;
    }
    match first {
        Some(slot) => Matches::One(slot),
        None => Matches::Zero,
    }
}

fn scan_window_links_prefix(
    state: &State,
    session_slot: SessionSlot,
    text: &[u8],
) -> Matches<LinkSlot> {
    let mut first = None;
    let mut cursor = state.session_record(session_slot).first_link;
    while let Some(link_slot) = cursor {
        let link = state.link_record(link_slot);
        if state.window_record(link.window).name.starts_with(text) {
            if let Some(prev) = first {
                return Matches::Many(prev);
            }
            first = Some(link_slot);
        }
        cursor = link.next_in_session;
    }
    match first {
        Some(slot) => Matches::One(slot),
        None => Matches::Zero,
    }
}

fn scan_window_links_glob(
    state: &State,
    session_slot: SessionSlot,
    pattern: &[u8],
    budget: &mut glob::WorkBudget,
) -> Result<Matches<LinkSlot>, FindLimitError> {
    let mut first = None;
    let mut cursor = state.session_record(session_slot).first_link;
    while let Some(link_slot) = cursor {
        let link = state.link_record(link_slot);
        let matched = glob::matches_budget(pattern, &state.window_record(link.window).name, budget)
            .map_err(FindLimitError::from_match_error)?;
        if matched {
            if let Some(prev) = first {
                return Ok(Matches::Many(prev));
            }
            first = Some(link_slot);
        }
        cursor = link.next_in_session;
    }
    Ok(match first {
        Some(slot) => Matches::One(slot),
        None => Matches::Zero,
    })
}

fn get_pane(
    eval: &Eval<'_>,
    mut fs: FindState,
    text: &[u8],
    only: bool,
    fixes: &mut FindFixes,
    budget: &mut glob::WorkBudget,
) -> Result<Result<FindState, FindState>, FindLimitError> {
    if text.starts_with(b"%") {
        let found = pane_by_id_text(eval.state, text);
        fs.pane = found.map(|slot| eval.state.pane_record(slot).id);
        let Some(pane_slot) = found else {
            return Ok(Err(fs));
        };
        let window_slot = eval.state.pane_record(pane_slot).window;
        fs.window = Some(eval.state.window_record(window_slot).id);
        return Ok(best_host(eval, fs, window_slot));
    }
    let seeded = FindState {
        pane: fs.pane,
        ..eval.current
    };
    match get_pane_in_window(eval, seeded, text, fixes) {
        Ok(found) => Ok(Ok(found)),
        Err(partial) => {
            if only {
                return Ok(Err(partial));
            }
            match get_window(eval, partial, text, false, budget)? {
                Ok(found) => Ok(Ok(use_active_pane(eval.state, found))),
                Err(failed) => Ok(Err(failed)),
            }
        }
    }
}

fn get_pane_in_session(
    eval: &Eval<'_>,
    mut fs: FindState,
    text: &[u8],
    fixes: &mut FindFixes,
) -> Result<FindState, FindState> {
    let Some(session_slot) = fs
        .session
        .and_then(|sid| eval.state.find_session_slot_by_id(sid))
    else {
        return Err(fs);
    };
    if text.starts_with(b"%") {
        let found = pane_by_id_text(eval.state, text);
        let Some(pane_slot) = found else {
            fs.pane = None;
            return Err(fs);
        };
        let pane = eval.state.pane_record(pane_slot);
        let window_slot = pane.window;
        if let Some(link_slot) = eval.state.best_link_to_window(session_slot, window_slot) {
            fs.pane = Some(pane.id);
            return Ok(select_link(eval.state, fs, session_slot, link_slot));
        }
        if eval.flags.contains(FindFlags::CANFAIL) {
            fs.window = None;
            fs.pane = None;
            fixes.push(FindFix::CanFailPartialState);
        } else {
            fs.window = Some(eval.state.window_record(window_slot).id);
            fs.pane = Some(pane.id);
        }
        return Err(fs);
    }
    let mut fs = use_current_link(eval.state, fs, session_slot);
    let cur_link = eval
        .state
        .link_record(eval.state.session_record(session_slot).current_link);
    fs.index = i32::try_from(cur_link.index).expect("link index fits in i32");
    get_pane_in_window(eval, fs, text, fixes)
}

fn get_pane_in_window(
    eval: &Eval<'_>,
    mut fs: FindState,
    text: &[u8],
    fixes: &mut FindFixes,
) -> Result<FindState, FindState> {
    if text.starts_with(b"%") {
        let found = pane_by_id_text(eval.state, text);
        let Some(pane_slot) = found else {
            fs.pane = None;
            return Err(fs);
        };
        let pane = eval.state.pane_record(pane_slot);
        let owning_window = eval.state.window_record(pane.window).id;
        if fs.window == Some(owning_window) {
            fs.pane = Some(pane.id);
            return Ok(fs);
        }
        if eval.flags.contains(FindFlags::CANFAIL) {
            fs.pane = None;
            fixes.push(FindFix::CanFailPartialState);
        } else {
            fs.pane = Some(pane.id);
        }
        return Err(fs);
    }
    let Some(window_slot) = fs
        .window
        .and_then(|wid| eval.state.find_window_slot_by_id(wid))
    else {
        return Err(fs);
    };
    let window = eval.state.window_record(window_slot);
    if text == b"!" {
        let pane = window
            .last_panes
            .first()
            .map(|&slot| eval.state.pane_record(slot).id);
        return select_pane(fs, pane);
    }
    for &(token, direction) in &PANE_DIRECTIONS {
        if text == token {
            let pane =
                resolve_neighbor_slot(eval.state, window_slot, window.active_pane, direction)
                    .map(|slot| eval.state.pane_record(slot).id);
            return select_pane(fs, pane);
        }
    }
    if starts_offset(text) {
        let Some(delta) = parse_offset(text) else {
            return Err(fs);
        };
        let selected = cycle_window_panes(eval.state, window_slot, window.active_pane, delta);
        fs.pane = Some(eval.state.pane_record(selected).id);
        return Ok(fs);
    }
    if let Some(idx) = strtonum(text, 0, i64::from(WINDOW_INDEX_MAX)) {
        let idx_u32 = u32::try_from(idx).expect("pane index bounded to 0..=INT_MAX");
        if let Some(pane_id) = pane_at_index(eval.state, window_slot, idx_u32) {
            fs.pane = Some(pane_id);
            return Ok(fs);
        }
    }
    let pos_pane = resolve_position_slot(eval.state, window_slot, text)
        .map(|slot| eval.state.pane_record(slot).id);
    select_pane(fs, pos_pane)
}

fn best_host(
    eval: &Eval<'_>,
    mut fs: FindState,
    window_slot: WindowSlot,
) -> Result<FindState, FindState> {
    let prefer_unattached = eval.flags.contains(FindFlags::PREFER_UNATTACHED);
    let Some(session_slot) = best_session_with_window(eval.state, prefer_unattached, window_slot)
    else {
        return Err(fs);
    };
    fs.session = Some(eval.state.session_record(session_slot).id);
    best_link(eval.state, fs, session_slot, window_slot)
}

fn best_link(
    state: &State,
    fs: FindState,
    session_slot: SessionSlot,
    window_slot: WindowSlot,
) -> Result<FindState, FindState> {
    match state.best_link_to_window(session_slot, window_slot) {
        Some(link_slot) => Ok(select_link(state, fs, session_slot, link_slot)),
        None => Err(fs),
    }
}

fn use_current_link(state: &State, mut fs: FindState, session_slot: SessionSlot) -> FindState {
    let session = state.session_record(session_slot);
    let link = state.link_record(session.current_link);
    fs.link = Some(LinkRef {
        session: session.id,
        index: link.index,
    });
    fs.window = Some(state.window_record(link.window).id);
    fs
}

fn select_link(
    state: &State,
    mut fs: FindState,
    session_slot: SessionSlot,
    link_slot: LinkSlot,
) -> FindState {
    let session = state.session_record(session_slot);
    let link = state.link_record(link_slot);
    fs.link = Some(LinkRef {
        session: session.id,
        index: link.index,
    });
    fs.window = Some(state.window_record(link.window).id);
    fs.index = i32::try_from(link.index).expect("link index fits in i32");
    fs
}

fn set_link(
    state: &State,
    mut fs: FindState,
    session_slot: SessionSlot,
    link_slot: Option<LinkSlot>,
) -> FindState {
    let sid = state.session_record(session_slot).id;
    fs.link = link_slot.map(|slot| LinkRef {
        session: sid,
        index: state.link_record(slot).index,
    });
    fs
}

fn try_link(
    state: &State,
    fs: FindState,
    session_slot: SessionSlot,
    link_slot: Option<LinkSlot>,
) -> Result<FindState, FindState> {
    match link_slot {
        Some(slot) => Ok(select_link(state, fs, session_slot, slot)),
        None => Err(set_link(state, fs, session_slot, None)),
    }
}

fn select_pane(mut fs: FindState, pane: Option<PaneId>) -> Result<FindState, FindState> {
    fs.pane = pane;
    if pane.is_some() { Ok(fs) } else { Err(fs) }
}

fn use_active_pane(state: &State, mut fs: FindState) -> FindState {
    fs.pane = fs
        .window
        .and_then(|wid| state.find_window_slot_by_id(wid))
        .map(|slot| {
            let active = state.window_record(slot).active_pane;
            state.pane_record(active).id
        });
    fs
}

fn starts_offset(text: &[u8]) -> bool {
    text.starts_with(b"+") || text.starts_with(b"-")
}

fn parse_offset(text: &[u8]) -> Option<i64> {
    let suffix = &text[1..];
    let count = if suffix.is_empty() {
        1_i64
    } else {
        strtonum(suffix, 1, i64::from(WINDOW_INDEX_MAX))?
    };
    Some(if text[0] == b'-' { -count } else { count })
}

fn cycle_session_links(
    state: &State,
    session_slot: SessionSlot,
    start: LinkSlot,
    delta: i64,
) -> LinkSlot {
    let session = state.session_record(session_slot);
    let len = i64::from(session.link_count);
    assert!(len > 0, "session must have at least one link");
    let mut pos = 0_i64;
    let mut cursor = session.first_link;
    while let Some(link_slot) = cursor {
        if link_slot == start {
            break;
        }
        pos += 1;
        cursor = state.link_record(link_slot).next_in_session;
    }
    let target_pos = (pos + delta).rem_euclid(len);
    let mut idx = 0_i64;
    let mut cursor = session.first_link;
    while let Some(link_slot) = cursor {
        if idx == target_pos {
            return link_slot;
        }
        idx += 1;
        cursor = state.link_record(link_slot).next_in_session;
    }
    unreachable!("target_pos is within session link count")
}

fn cycle_window_panes(
    state: &State,
    window_slot: WindowSlot,
    start: PaneSlot,
    delta: i64,
) -> PaneSlot {
    let window = state.window_record(window_slot);
    let len = i64::from(window.pane_count);
    assert!(len > 0, "window must have at least one pane");
    let mut pos = 0_i64;
    let mut cursor = Some(window.first_pane);
    while let Some(pane_slot) = cursor {
        if pane_slot == start {
            break;
        }
        pos += 1;
        cursor = state.pane_record(pane_slot).next_in_window;
    }
    let target_pos = (pos + delta).rem_euclid(len);
    let mut idx = 0_i64;
    let mut cursor = Some(window.first_pane);
    while let Some(pane_slot) = cursor {
        if idx == target_pos {
            return pane_slot;
        }
        idx += 1;
        cursor = state.pane_record(pane_slot).next_in_window;
    }
    unreachable!("target_pos is within window pane count")
}

fn pane_at_index(state: &State, window_slot: WindowSlot, target_index: u32) -> Option<PaneId> {
    let window = state.window_record(window_slot);
    let mut current = window.pane_base_index;
    let mut cursor = Some(window.first_pane);
    while let Some(pane_slot) = cursor {
        let pane = state.pane_record(pane_slot);
        if current == target_index {
            return Some(pane.id);
        }
        current = current.wrapping_add(1);
        cursor = pane.next_in_window;
    }
    None
}

fn last_link_in_session(state: &State, session_slot: SessionSlot) -> Option<LinkSlot> {
    let mut cursor = state.session_record(session_slot).first_link?;
    while let Some(next) = state.link_record(cursor).next_in_session {
        cursor = next;
    }
    Some(cursor)
}

fn id_from_text(sigil: u8, text: &[u8]) -> Option<u32> {
    let rest = text.strip_prefix(&[sigil])?;
    let value = strtonum(rest, 0, i64::from(u32::MAX))?;
    u32::try_from(value).ok()
}

fn session_by_id_text(state: &State, text: &[u8]) -> Option<SessionSlot> {
    let id = SessionId::new(id_from_text(b'$', text)?);
    state.find_session_slot_by_id(id)
}

fn window_by_id_text(state: &State, text: &[u8]) -> Option<WindowSlot> {
    let id = WindowId::new(id_from_text(b'@', text)?);
    state.find_window_slot_by_id(id)
}

pub(crate) fn pane_id_from_text(text: &[u8]) -> Option<PaneId> {
    Some(PaneId::new(id_from_text(b'%', text)?))
}

fn pane_by_id_text(state: &State, text: &[u8]) -> Option<PaneSlot> {
    state.find_pane_slot_by_id(pane_id_from_text(text)?)
}

fn failed_diagnostic(flags: FindFlags, message: Vec<u8>, state: FindState) -> FindOutcome {
    FindOutcome::Failed {
        message,
        reported: !flags.is_silent(),
        state,
    }
}

fn failed_prefixed(
    flags: FindFlags,
    prefix: &[u8],
    suffix: &[u8],
    state: FindState,
) -> FindOutcome {
    let mut message = Vec::with_capacity(prefix.len() + suffix.len());
    message.extend_from_slice(prefix);
    message.extend_from_slice(suffix);
    failed_diagnostic(flags, message, state)
}
