use multiplexer_modes::prompt::{
    KeyOutcome as PromptKeyOutcome, Prompt, PromptConfig, PromptFlags, PromptHistory, PromptType,
};
use multiplexer_state::{LinkRef, PaneId, SessionId, State, find::FindState};
use multiplexer_text::key::{self, KeyCode};
use multiplexer_view::format_width;

use crate::{
    expand::ExpandError,
    io::{PaneFactQuery, ResolvedFactValue},
    stores::Stores,
    variables::FormatTarget,
};

use super::exit::pop_pane_mode_restoring_zoom;
use super::options::{session_key_mode, session_word_separators};
use super::prompt::queue_substituted_template;
use super::templates::expand_with_stores_facts;
use super::{
    CommandTemplate, FUZZY_BONUS_BOUNDARY, FUZZY_BONUS_CONSECUTIVE, FUZZY_BONUS_EXACT,
    FUZZY_BONUS_PREFIX, FUZZY_BONUS_START, FUZZY_BONUS_SUFFIX, FUZZY_PENALTY_GAP,
    FUZZY_PENALTY_LEADING, FUZZY_PENALTY_LEADING_MAX, KeyStepResult, ModeCommandOrder, PaneMode,
    SWITCH_ITEMS_MAX, SwitchItem, SwitchModeState, SwitchScope,
};

pub(crate) fn build_switch_items(
    stores: &Stores,
    state: &mut SwitchModeState,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<(), ExpandError> {
    state.items.clear();
    let mut order = 0u32;
    let mut sessions = Vec::new();
    stores.state.collect_sessions(&mut sessions);
    match state.scope {
        SwitchScope::Session => {
            for sid in sessions {
                if order >= SWITCH_ITEMS_MAX {
                    break;
                }
                let Some(_) = stores.state.session(sid) else {
                    continue;
                };
                let target = FormatTarget::from_defaults(&stores.state, Some(sid), None, None);
                let text = expand_with_stores_facts(stores, &state.format, target, resolved_facts)?;
                state.items.push(SwitchItem {
                    session: sid,
                    window_index: None,
                    text,
                    matched_cols: Vec::new(),
                    score: 0,
                    order,
                });
                order += 1;
            }
        }
        SwitchScope::Window => {
            for sid in sessions {
                let Some(_) = stores.state.session(sid) else {
                    continue;
                };
                let mut links = Vec::new();
                stores.state.collect_session_links(sid, &mut links);
                for link in links {
                    if order >= SWITCH_ITEMS_MAX {
                        break;
                    }
                    let target = FormatTarget::from_defaults(
                        &stores.state,
                        Some(sid),
                        Some(link.index),
                        None,
                    );
                    let text =
                        expand_with_stores_facts(stores, &state.format, target, resolved_facts)?;
                    state.items.push(SwitchItem {
                        session: sid,
                        window_index: Some(link.index),
                        text,
                        matched_cols: Vec::new(),
                        score: 0,
                        order,
                    });
                    order += 1;
                }
            }
        }
    }
    filter_switch_matches(state);
    Ok(())
}

fn filter_switch_matches(state: &mut SwitchModeState) {
    state.matches.clear();
    let width = state.width.max(1);
    for (idx, item) in state.items.iter_mut().enumerate() {
        item.matched_cols.clear();
        if state.filter.is_empty() {
            item.score = 0;
            state.matches.push(idx);
            continue;
        }
        let _display_cols = format_width(&item.text);
        if let Some((score, cols)) = fuzzy_match_with_cols(&state.filter, &item.text, width) {
            item.score = score;
            item.matched_cols = cols;
            state.matches.push(idx);
        }
    }
    crate::small_sort::sort_stable_by(&mut state.matches, |&a, &b| {
        let ia = &state.items[a];
        let ib = &state.items[b];
        ib.score
            .cmp(&ia.score)
            .then_with(|| ia.order.cmp(&ib.order))
    });
    set_switch_current(state, 0);
}

fn switch_visible_rows(state: &SwitchModeState) -> u32 {
    state.height.saturating_sub(1)
}

fn set_switch_current(state: &mut SwitchModeState, desired: u32) {
    let count = u32::try_from(state.matches.len()).unwrap_or(u32::MAX);
    if count == 0 {
        state.current = 0;
        state.offset = 0;
        return;
    }
    let clamped = desired.min(count - 1);
    state.current = clamped;
    let visible = switch_visible_rows(state);
    if state.current < state.offset {
        state.offset = state.current;
    } else if visible > 0 && state.current >= state.offset.saturating_add(visible) {
        state.offset = state.current + 1 - visible;
    }
}

pub(super) fn handle_switch_mode_key(
    stores: &mut Stores,
    pane: PaneId,
    key: KeyCode,
    step: &mut KeyStepResult,
) {
    let raw = translate_switch_key(key.raw());
    if raw == u64::from(b'\r') || raw == u64::from(b'\n') {
        accept_switch_selection(stores, pane, step);
        return;
    }
    if is_switch_cancel_key(raw) {
        pop_pane_mode_restoring_zoom(stores, pane, step);
        return;
    }
    let keep_open = step_switch_prompt(stores, pane, raw);
    if !keep_open {
        pop_pane_mode_restoring_zoom(stores, pane, step);
    }
}

fn resolve_switch_item_target(
    state: &State,
    session: SessionId,
    window_index: Option<u32>,
) -> Option<(Vec<u8>, FindState)> {
    let sess = state.session(session)?;
    let link_idx = window_index.unwrap_or(sess.current_window_index);
    let link = state.window_link(session, link_idx)?;
    let win = state.window(link.window)?;
    let target = match window_index {
        None => {
            let mut tgt = Vec::with_capacity(sess.name.len() + 2);
            tgt.push(b'=');
            tgt.extend_from_slice(sess.name);
            tgt.push(b':');
            tgt
        }
        Some(idx) => {
            let idx_str = idx.to_string();
            let mut tgt = Vec::with_capacity(sess.name.len() + idx_str.len() + 3);
            tgt.push(b'=');
            tgt.extend_from_slice(sess.name);
            tgt.push(b':');
            tgt.extend_from_slice(idx_str.as_bytes());
            tgt.push(b'.');
            tgt
        }
    };
    let fs = FindState {
        session: Some(session),
        link: Some(LinkRef {
            session,
            index: link.index,
        }),
        window: Some(link.window),
        pane: Some(win.active_pane),
        index: -1,
    };
    Some((target, fs))
}

fn accept_switch_selection(stores: &mut Stores, pane: PaneId, step: &mut KeyStepResult) {
    let chosen = stores
        .modes
        .pane(pane)
        .and_then(|p| p.stack.last())
        .and_then(|entry| match &entry.mode {
            PaneMode::Switch(sw) => {
                let item_idx = *sw.matches.get(sw.current as usize)?;
                let item = sw.items.get(item_idx)?;
                Some((sw.command.clone(), item.session, item.window_index))
            }
            _ => None,
        });
    let Some((template, session, window_index)) = chosen else {
        return;
    };
    let Some((target, fs)) = resolve_switch_item_target(&stores.state, session, window_index)
    else {
        return;
    };
    pop_pane_mode_restoring_zoom(stores, pane, step);
    queue_substituted_template(
        stores,
        &template,
        &[target.as_slice()],
        fs,
        ModeCommandOrder::FollowKey,
        step,
    );
}

fn step_switch_prompt(stores: &mut Stores, pane: PaneId, raw: u64) -> bool {
    let paste_top = stores.buffers.top().map(|b| b.data.to_vec());
    let Some(PaneMode::Switch(sw)) = stores
        .modes
        .pane_mut(pane)
        .and_then(|p| p.stack.last_mut())
        .map(|e| &mut e.mode)
    else {
        return true;
    };
    let mut scratch_history = PromptHistory::try_new(0).expect("zero history limit fits");
    let mapped_key = KeyCode::from_raw(raw);
    let outcome = sw
        .prompt
        .handle_key(mapped_key, &mut scratch_history, paste_top.as_deref());
    match outcome {
        PromptKeyOutcome::Incremental { text, .. } => {
            sw.filter = text;
            filter_switch_matches(sw);
            true
        }
        PromptKeyOutcome::Move(_) | PromptKeyOutcome::NotHandled => {
            move_switch_selection(sw, raw);
            true
        }
        PromptKeyOutcome::Cancelled => false,
        PromptKeyOutcome::Changed
        | PromptKeyOutcome::Unchanged
        | PromptKeyOutcome::Accepted(_)
        | PromptKeyOutcome::AcceptedNotHandled(_)
        | PromptKeyOutcome::Complete(_)
        | PromptKeyOutcome::LimitExceeded => true,
    }
}

const fn translate_switch_key(raw: u64) -> u64 {
    const CTRL_P: u64 = (b'p' as u64) | key::CTRL;
    const CTRL_K: u64 = (b'k' as u64) | key::CTRL;
    const CTRL_N: u64 = (b'n' as u64) | key::CTRL;
    const CTRL_J: u64 = (b'j' as u64) | key::CTRL;
    const KEY_UP: u64 = 0x0000_0002_0000_001b;
    const KEY_DOWN: u64 = 0x0000_0002_0000_001c;
    match raw {
        CTRL_P | CTRL_K => KEY_UP,
        CTRL_N | CTRL_J => KEY_DOWN,
        other => other,
    }
}

const fn is_switch_cancel_key(raw: u64) -> bool {
    const CTRL_LBRACKET: u64 = (b'[' as u64) | key::CTRL;
    const CTRL_C: u64 = (b'c' as u64) | key::CTRL;
    const CTRL_G: u64 = (b'g' as u64) | key::CTRL;
    matches!(raw, 0x1b | CTRL_LBRACKET | CTRL_C | CTRL_G)
}

fn move_switch_selection(sw: &mut SwitchModeState, raw: u64) {
    const KEY_HOME: u64 = 0x0000_0002_0000_0016;
    const KEY_END: u64 = 0x0000_0002_0000_0017;
    const KEY_NPAGE: u64 = 0x0000_0002_0000_0018;
    const KEY_PPAGE: u64 = 0x0000_0002_0000_0019;
    const KEY_UP: u64 = 0x0000_0002_0000_001b;
    const KEY_DOWN: u64 = 0x0000_0002_0000_001c;
    let size = u32::try_from(sw.matches.len()).unwrap_or(u32::MAX);
    if size == 0 {
        return;
    }
    let current = sw.current;
    let visible = switch_visible_rows(sw);
    match raw {
        KEY_UP => set_switch_current(sw, if current == 0 { size - 1 } else { current - 1 }),
        KEY_DOWN => set_switch_current(sw, if current + 1 >= size { 0 } else { current + 1 }),
        KEY_PPAGE => set_switch_current(sw, current.saturating_sub(visible)),
        KEY_NPAGE => set_switch_current(sw, current.saturating_add(visible)),
        KEY_HOME => set_switch_current(sw, 0),
        KEY_END => set_switch_current(sw, size - 1),
        _ => {}
    }
}

fn fuzzy_match_with_cols(pattern: &[u8], text: &[u8], width: u32) -> Option<(u32, Vec<u32>)> {
    if width == 0 {
        return None;
    }
    let trimmed = pattern
        .iter()
        .position(|&b| b != b' ' && b != b'|')
        .map_or(&[][..], |pos| &pattern[pos..]);
    if trimmed.is_empty() {
        return Some((0, Vec::new()));
    }
    let fold = !pattern.iter().any(u8::is_ascii_uppercase);
    let visible = strip_tmux_styles(text);
    let mut found = false;
    let mut best_score = 0i32;
    let mut best_cols = Vec::new();
    for group in pattern.split(|&b| b == b'|') {
        if let Some((group_score, group_cols)) = fuzzy_match_group(group, &visible, fold, width)
            && (!found || group_score > best_score)
        {
            found = true;
            best_score = group_score;
            best_cols = group_cols;
        }
    }
    if !found {
        return None;
    }
    Some((
        u32::try_from(best_score.max(0)).unwrap_or(u32::MAX),
        best_cols,
    ))
}

fn strip_tmux_styles(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut idx = 0usize;
    while idx < text.len() {
        if text[idx] == b'#' {
            let mut hashes = 0usize;
            while idx + hashes < text.len() && text[idx + hashes] == b'#' {
                hashes += 1;
            }
            if text.get(idx + hashes) == Some(&b'[') {
                out.extend(std::iter::repeat_n(b'#', hashes / 2));
                if hashes.is_multiple_of(2) {
                    out.push(b'[');
                    idx += hashes + 1;
                } else if let Some(rel_end) =
                    text[idx + hashes + 1..].iter().position(|&b| b == b']')
                {
                    idx += hashes + 1 + rel_end + 1;
                } else {
                    break;
                }
                continue;
            }
            let leading = if hashes.is_multiple_of(2) {
                hashes / 2
            } else {
                hashes / 2 + 1
            };
            out.extend(std::iter::repeat_n(b'#', leading));
            idx += hashes;
            continue;
        }
        let byte = text[idx];
        if byte > 0x1f && byte != 0x7f {
            out.push(byte);
        }
        idx += 1;
    }
    out
}

fn fuzzy_match_group(
    group: &[u8],
    visible: &[u8],
    fold: bool,
    width: u32,
) -> Option<(i32, Vec<u32>)> {
    let mut any = false;
    let mut total = 0i32;
    let mut cols = Vec::new();
    for raw_term in group.split(|&b| b == b' ') {
        if raw_term.is_empty() {
            continue;
        }
        let term = parse_fuzzy_term(raw_term)?;
        any = true;
        let matched = if term.exact {
            fuzzy_match_exact(term.bytes, visible, fold, term.prefix, term.suffix)
        } else {
            fuzzy_match_subseq(term.bytes, visible, fold)
        };
        if term.inverse {
            if matched.is_some() {
                return None;
            }
        } else {
            let (score, positions) = matched?;
            total = total.saturating_add(score);
            for pos in positions {
                if let Ok(col) = u32::try_from(pos)
                    && col < width
                    && !cols.contains(&col)
                {
                    cols.push(col);
                }
            }
        }
    }
    if any {
        crate::small_sort::sort_unstable(&mut cols);
        Some((total, cols))
    } else {
        None
    }
}

struct FuzzyTerm<'a> {
    inverse: bool,
    exact: bool,
    prefix: bool,
    suffix: bool,
    bytes: &'a [u8],
}

fn parse_fuzzy_term(mut raw: &[u8]) -> Option<FuzzyTerm<'_>> {
    if raw.is_empty() {
        return None;
    }
    let mut inverse = false;
    let mut exact = false;
    let mut prefix = false;
    let mut suffix = false;
    if let Some(rest) = raw.strip_prefix(b"!") {
        inverse = true;
        raw = rest;
    }
    if let Some(rest) = raw.strip_prefix(b"'") {
        exact = true;
        raw = rest;
    } else if let Some(rest) = raw.strip_prefix(b"^") {
        exact = true;
        prefix = true;
        raw = rest;
    }
    if let Some(rest) = raw.strip_suffix(b"$") {
        exact = true;
        suffix = true;
        raw = rest;
    }
    if raw.is_empty() {
        return None;
    }
    if inverse {
        exact = true;
    }
    Some(FuzzyTerm {
        inverse,
        exact,
        prefix,
        suffix,
        bytes: raw,
    })
}

const fn fuzzy_eq(a: u8, b: u8, fold: bool) -> bool {
    if fold {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

fn fuzzy_is_boundary(byte: u8) -> bool {
    b" -_/.:".contains(&byte)
}

fn fuzzy_match_exact(
    tok: &[u8],
    hay: &[u8],
    fold: bool,
    prefix: bool,
    suffix: bool,
) -> Option<(i32, Vec<usize>)> {
    if tok.is_empty() || tok.len() > hay.len() {
        return None;
    }
    let (start, end) = match (prefix, suffix) {
        (true, true) => {
            if tok.len() != hay.len() {
                return None;
            }
            (0, 1)
        }
        (true, false) => (0, 1),
        (false, true) => {
            let s = hay.len() - tok.len();
            (s, s + 1)
        }
        (false, false) => (0, hay.len() - tok.len() + 1),
    };
    let mut best: Option<(i32, usize)> = None;
    for pos in start..end {
        let eq = tok
            .iter()
            .zip(&hay[pos..pos + tok.len()])
            .all(|(&a, &b)| fuzzy_eq(a, b, fold));
        if !eq {
            continue;
        }
        let score = score_exact(pos, tok.len(), hay, prefix, suffix);
        if best.is_none_or(|(prev, _)| score > prev) {
            best = Some((score, pos));
        }
    }
    best.map(|(score, pos)| (score, (pos..pos + tok.len()).collect()))
}

fn score_exact(start: usize, tok_len: usize, hay: &[u8], prefix: bool, suffix: bool) -> i32 {
    let tok_i = i32::try_from(tok_len).unwrap_or(i32::MAX / 8);
    let mut score = FUZZY_BONUS_EXACT + tok_i.saturating_mul(FUZZY_BONUS_CONSECUTIVE);
    if prefix {
        score += FUZZY_BONUS_PREFIX;
    }
    if suffix {
        score += FUZZY_BONUS_SUFFIX;
    }
    if start == 0 {
        score += FUZZY_BONUS_START;
    } else if fuzzy_is_boundary(hay[start - 1]) {
        score += FUZZY_BONUS_BOUNDARY;
    }
    let lead = i32::try_from(start).unwrap_or(FUZZY_PENALTY_LEADING_MAX);
    score -= lead.min(FUZZY_PENALTY_LEADING_MAX) * FUZZY_PENALTY_LEADING;
    if !prefix && !suffix {
        let trailing = i32::try_from(hay.len().saturating_sub(start + tok_len)).unwrap_or(0);
        score = score.saturating_sub(trailing);
    }
    score
}

fn fuzzy_match_subseq(tok: &[u8], hay: &[u8], fold: bool) -> Option<(i32, Vec<usize>)> {
    if tok.is_empty() || hay.is_empty() || tok.len() > hay.len() {
        return None;
    }
    let mut positions = vec![0usize; tok.len()];
    let mut ci = 0usize;
    for (pi, &tb) in tok.iter().enumerate() {
        while ci < hay.len() && !fuzzy_eq(tb, hay[ci], fold) {
            ci += 1;
        }
        if ci == hay.len() {
            return None;
        }
        positions[pi] = ci;
        ci += 1;
    }
    let mut back = positions[tok.len() - 1];
    for pi in (0..tok.len()).rev() {
        loop {
            if fuzzy_eq(tok[pi], hay[back], fold) {
                positions[pi] = back;
                break;
            }
            if back == 0 {
                return None;
            }
            back -= 1;
        }
        if pi > 0 {
            back = back.saturating_sub(1);
        }
    }
    let score = score_positions(&positions, hay);
    Some((score, positions))
}

fn score_positions(pos: &[usize], hay: &[u8]) -> i32 {
    if pos.is_empty() {
        return 0;
    }
    let mut score = 0i32;
    if pos[0] == 0 {
        score += FUZZY_BONUS_START;
    } else {
        if fuzzy_is_boundary(hay[pos[0] - 1]) {
            score += FUZZY_BONUS_BOUNDARY;
        }
        let lead = i32::try_from(pos[0]).unwrap_or(FUZZY_PENALTY_LEADING_MAX);
        score -= lead.min(FUZZY_PENALTY_LEADING_MAX) * FUZZY_PENALTY_LEADING;
    }
    for i in 1..pos.len() {
        if pos[i] == pos[i - 1] + 1 {
            score += FUZZY_BONUS_CONSECUTIVE;
        } else if fuzzy_is_boundary(hay[pos[i] - 1]) {
            score += FUZZY_BONUS_BOUNDARY;
        }
    }
    let span = pos[pos.len() - 1].saturating_sub(pos[0]) + 1;
    let gap = i32::try_from(span.saturating_sub(pos.len())).unwrap_or(0);
    score.saturating_sub(gap.saturating_mul(FUZZY_PENALTY_GAP))
}

pub(crate) enum SwitchInitError {
    Expand(ExpandError),
    Message(Vec<u8>),
}

#[expect(
    clippy::too_many_arguments,
    reason = "switch mode state carries scope, format, command, dimensions and resolved facts"
)]
pub(crate) fn make_switch_mode_state(
    stores: &Stores,
    scope: SwitchScope,
    format: Vec<u8>,
    command: CommandTemplate,
    session: Option<SessionId>,
    width: u32,
    height: u32,
    resolved_facts: &[(PaneFactQuery, ResolvedFactValue)],
) -> Result<SwitchModeState, SwitchInitError> {
    let key_mode = session_key_mode(&stores.options, session);
    let word_separators = session_word_separators(&stores.options, session);
    let prompt_flags = PromptFlags::INCREMENTAL
        | PromptFlags::NOFORMAT
        | PromptFlags::IS_MODE
        | PromptFlags::EDIT_ARROWS;
    let prompt = Prompt::try_new(&PromptConfig {
        label: b"(search) ",
        initial: b"",
        key_mode,
        prompt_type: PromptType::Search,
        flags: prompt_flags,
        word_separators: &word_separators,
    })
    .map_err(|err| SwitchInitError::Message(err.to_string().into_bytes()))?;
    let mut state = SwitchModeState {
        scope,
        format,
        command,
        filter: Vec::new(),
        prompt,
        items: Vec::new(),
        matches: Vec::new(),
        current: 0,
        offset: 0,
        width,
        height,
    };
    build_switch_items(stores, &mut state, resolved_facts).map_err(SwitchInitError::Expand)?;
    Ok(state)
}
