use std::collections::HashMap;
use std::env;
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use multiplexer_format::{
    CaseFold, CharacterInfo, ClientQuery, EnvironmentScope, ExpandError, ExpandOutcome, Flags,
    Locals, Lookup, LookupMode, LoopKind, LoopRowSink, ObjectKind, OptionScope, Order, RowKind,
    Scratch, SortCriteria, SortDirection, Template, TimeZone, Value, ValueBuf, expand,
};
use multiplexer_text::push_display;

enum ScopeValue {
    Text(Vec<u8>),
    Time(i64),
}

#[derive(Default)]
struct RequestScope {
    values: Vec<(Vec<u8>, ScopeValue)>,
    environ: Vec<(Vec<u8>, Vec<u8>)>,
    has_session: bool,
    has_window: bool,
    has_pane: bool,
    names: Vec<(ObjectKind, Vec<u8>)>,
    terminal: bool,
    client: Vec<((ClientQuery, Vec<u8>), Vec<u8>)>,
    theme: Vec<(u32, i32)>,
    index: u32,
    options: Vec<(Vec<u8>, Vec<u8>)>,
    rows: Vec<(LoopKind, Vec<(u32, bool)>)>,
    sorted: Vec<((LoopKind, SortCriteria), Vec<(u32, bool)>)>,
}

impl RequestScope {
    fn lookup_exact(&self, key: &[u8]) -> Option<Value<'_>> {
        for (name, value) in self.values.iter().rev() {
            if name.as_slice() == key {
                return Some(match value {
                    ScopeValue::Text(bytes) => Value::Text(bytes.as_slice()),
                    ScopeValue::Time(secs) => Value::Time(*secs),
                });
            }
        }
        None
    }

    fn lookup_scope_value(&self, key: &[u8]) -> Option<Value<'_>> {
        if let Some(found) = self.lookup_exact(key) {
            return Some(found);
        }
        let base = parse_user_option_array_base(key)?;
        self.lookup_exact(base)
    }

    fn lookup_env(&self, key: &[u8]) -> Option<&[u8]> {
        for (name, value) in self.environ.iter().rev() {
            if name.as_slice() == key {
                return Some(value.as_slice());
            }
        }
        None
    }
}

fn parse_user_option_array_base(input: &[u8]) -> Option<&[u8]> {
    if input.is_empty() {
        return None;
    }
    let open = input.iter().position(|&b| b == b'[')?;
    let base = &input[..open];
    if base.first() != Some(&b'@') {
        return None;
    }
    let suffix = &input[open + 1..];
    let close = suffix.iter().position(|&b| b == b']')?;
    if close + 1 != suffix.len() {
        return None;
    }
    let key = &suffix[..close];
    if key.is_empty() {
        return None;
    }
    if key.iter().all(u8::is_ascii_digit) {
        let mut acc: u64 = 0;
        for &byte in key {
            acc = acc
                .saturating_mul(10)
                .saturating_add(u64::from(byte - b'0'));
            if acc > u64::from(u32::MAX) {
                return None;
            }
        }
    }
    Some(base)
}

#[derive(Default)]
struct RequestState {
    scopes: HashMap<u32, RequestScope>,
    glob: Vec<((bool, Vec<u8>, Vec<u8>), bool)>,
    flags: Flags,
    now: i64,
    zone: Option<(i64, Vec<u8>)>,
    origin: u64,
    widths: Vec<(u32, u32, u32)>,
    characters: HashMap<u32, CharacterInfo>,
}

impl Lookup for RequestState {
    type Scope = u32;

    fn lookup<'a>(
        &'a self,
        scope: u32,
        mode: LookupMode,
        locals: &'a Locals<'a>,
        name: &[u8],
        _out: &mut ValueBuf<'_>,
    ) -> Value<'a> {
        if let Some(value) = locals.get(name) {
            return Value::Text(value);
        }
        let Some(sc) = self.scopes.get(&scope) else {
            return Value::Missing;
        };
        if let Some(value) = sc.lookup_scope_value(name) {
            return value;
        }
        if mode == LookupMode::Ordinary
            && let Some(value) = sc.lookup_env(name)
        {
            return Value::Text(value);
        }
        Value::Missing
    }

    fn has_object(&self, scope: u32, kind: ObjectKind) -> bool {
        let Some(sc) = self.scopes.get(&scope) else {
            return false;
        };
        match kind {
            ObjectKind::Session => sc.has_session,
            ObjectKind::Window => sc.has_window,
            ObjectKind::Pane => sc.has_pane,
        }
    }

    fn name_exists(&self, scope: u32, kind: ObjectKind, name: &[u8]) -> bool {
        let Some(sc) = self.scopes.get(&scope) else {
            return false;
        };
        sc.names
            .iter()
            .any(|(k, n)| *k == kind && n.as_slice() == name)
    }

    fn client_query<'a>(&'a self, scope: u32, query: ClientQuery, name: &[u8]) -> &'a [u8] {
        let Some(sc) = self.scopes.get(&scope) else {
            return b"";
        };
        if !sc.terminal {
            return b"";
        }
        for ((q, k), v) in sc.client.iter().rev() {
            if *q == query && k.as_slice() == name {
                return v.as_slice();
            }
        }
        if query == ClientQuery::Environment {
            b""
        } else {
            b"0"
        }
    }

    fn theme_colour(&self, scope: u32, index: u32) -> Option<i32> {
        let sc = self.scopes.get(&scope)?;
        for &(idx, colour) in sc.theme.iter().rev() {
            if idx == index {
                return Some(colour);
            }
        }
        None
    }

    fn loop_rows(
        &self,
        scope: u32,
        kind: LoopKind,
        sort: SortCriteria,
        sink: &mut LoopRowSink<'_, u32>,
    ) {
        let Some(sc) = self.scopes.get(&scope) else {
            return;
        };
        let mut from_sorted = None;
        for ((k, s), items) in sc.sorted.iter().rev() {
            if *k == kind && *s == sort {
                from_sorted = Some(items.as_slice());
                break;
            }
        }
        let (items, reverse_default): (&[(u32, bool)], bool) = if let Some(sorted) = from_sorted {
            (sorted, false)
        } else {
            let mut default = &[][..];
            for (k, items) in sc.rows.iter().rev() {
                if *k == kind {
                    default = items.as_slice();
                    break;
                }
            }
            (default, sort.direction == SortDirection::Descending)
        };
        let push_item = |row_id: u32, current: bool, sink: &mut LoopRowSink<'_, u32>| {
            let child = self.scopes.get(&row_id);
            let row_kind = if current {
                RowKind::Current
            } else {
                RowKind::Ordinary
            };
            let index = child.map_or(0, |c| c.index);
            let target_scope = match kind {
                LoopKind::Options(_) | LoopKind::Environment(_) => scope,
                LoopKind::Sessions | LoopKind::Windows | LoopKind::Panes | LoopKind::Clients => {
                    row_id
                }
            };
            sink.push_row(target_scope, row_kind, index);
            if let Some(c) = child {
                for (name, val) in c.options.iter().rev() {
                    sink.push_user_option(name, val);
                }
                if matches!(kind, LoopKind::Options(_) | LoopKind::Environment(_)) {
                    for (name, val) in c.values.iter().rev() {
                        if let ScopeValue::Text(bytes) = val {
                            sink.push_entry(name, bytes);
                        }
                    }
                }
            }
        };
        if reverse_default {
            for &(row_id, current) in items.iter().rev() {
                push_item(row_id, current, sink);
            }
        } else {
            for &(row_id, current) in items {
                push_item(row_id, current, sink);
            }
        }
    }

    fn now_seconds(&self) -> i64 {
        self.now
    }

    fn time_zone(&self) -> Option<TimeZone<'_>> {
        self.zone.as_ref().map(|(offset, abbr)| TimeZone {
            offset_seconds: *offset,
            abbreviation: abbr.as_slice(),
        })
    }

    fn origin_ms(&self) -> u64 {
        self.origin
    }

    fn glob(&self, fold: CaseFold, pattern: &[u8], text: &[u8]) -> Option<bool> {
        let want_fold = fold == CaseFold::Insensitive;
        for ((f, p, t), hit) in self.glob.iter().rev() {
            if *f == want_fold && p.as_slice() == pattern && t.as_slice() == text {
                return Some(*hit);
            }
        }
        None
    }

    fn char_width(&self, code_point: u32) -> Option<u32> {
        for &(first, last, cols) in self.widths.iter().rev() {
            if first <= code_point && code_point <= last {
                return Some(cols);
            }
        }
        Some(multiplexer_text::width::code_point(code_point))
    }

    fn character_info(&self, code_point: u32) -> Option<CharacterInfo> {
        self.characters.get(&code_point).copied()
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text == "-" {
        return Some(Vec::new());
    }
    let bytes = text.as_bytes();
    let (pairs, rem) = bytes.as_chunks::<2>();
    if !rem.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for &[hi, lo] in pairs {
        let val = (hex_value(hi)? << 4) | hex_value(lo)?;
        if val == 0 {
            return None;
        }
        out.push(val);
    }
    Some(out)
}

fn encode_hex(input: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if input.is_empty() {
        out.push(b'-');
        return;
    }
    out.reserve(input.len() * 2);
    for &byte in input {
        out.push(HEX[usize::from(byte >> 4)]);
        out.push(HEX[usize::from(byte & 0xf)]);
    }
}

fn parse_bool(text: &str) -> Option<bool> {
    match text {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn parse_nat_u32(text: &str) -> Option<u32> {
    if let Some(hex) = text.strip_prefix("0x") {
        if hex.is_empty() {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    } else {
        text.parse::<u32>().ok()
    }
}

fn parse_object_kind(text: &str) -> Option<ObjectKind> {
    match text {
        "session" => Some(ObjectKind::Session),
        "window" => Some(ObjectKind::Window),
        "pane" => Some(ObjectKind::Pane),
        _ => None,
    }
}

fn parse_client_query(text: &str) -> Option<ClientQuery> {
    match text {
        "capability" => Some(ClientQuery::Capability),
        "feature" => Some(ClientQuery::Feature),
        "environment" => Some(ClientQuery::Environment),
        _ => None,
    }
}

fn parse_loop_kind(text: &str) -> Option<LoopKind> {
    match text {
        "sessions" => Some(LoopKind::Sessions),
        "windows" => Some(LoopKind::Windows),
        "panes" => Some(LoopKind::Panes),
        "clients" => Some(LoopKind::Clients),
        "options-server" => Some(LoopKind::Options(OptionScope::Server)),
        "options-session" => Some(LoopKind::Options(OptionScope::Session)),
        "options-window" => Some(LoopKind::Options(OptionScope::Window)),
        "options-pane" => Some(LoopKind::Options(OptionScope::Pane)),
        "options-global-session" => Some(LoopKind::Options(OptionScope::GlobalSession)),
        "options-global-window" => Some(LoopKind::Options(OptionScope::GlobalWindow)),
        "environment-session" => Some(LoopKind::Environment(EnvironmentScope::Session)),
        "environment-global" => Some(LoopKind::Environment(EnvironmentScope::Global)),
        "environment-client" => Some(LoopKind::Environment(EnvironmentScope::Client)),
        _ => None,
    }
}

fn parse_order(text: &str) -> Option<Order> {
    match text {
        "natural" => Some(Order::Natural),
        "index" => Some(Order::Index),
        "name" => Some(Order::Name),
        "activity" => Some(Order::Activity),
        "creation" => Some(Order::Creation),
        "z" => Some(Order::ZIndex),
        _ => None,
    }
}

fn parse_row_items(state: &RequestState, fields: &[&str]) -> Option<Vec<(u32, bool)>> {
    let mut rows = Vec::with_capacity(fields.len());
    for &item in fields {
        let (id_str, current) = match item.strip_suffix('*') {
            Some(prefix) => (prefix, true),
            None => (item, false),
        };
        let id = id_str.parse::<u32>().ok()?;
        if !state.scopes.contains_key(&id) {
            return None;
        }
        rows.push((id, current));
    }
    Some(rows)
}

fn write_json_escaped(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for byte in text.bytes() {
        match byte {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b if b < 0x20 => {
                push_display(out, format_args!("\\u{b:04x}"));
            }
            b => out.push(b),
        }
    }
    out.push(b'"');
}

fn log_difference(path: &str, raw_request: &str, quirks: &[&str]) {
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let mut line = Vec::with_capacity(raw_request.len() + 64);
    line.extend_from_slice(b"{\"request\":");
    write_json_escaped(raw_request, &mut line);
    line.extend_from_slice(b",\"quirks\":[");
    for (idx, quirk) in quirks.iter().enumerate() {
        if idx > 0 {
            line.push(b',');
        }
        write_json_escaped(quirk, &mut line);
    }
    line.extend_from_slice(b"]}\n");
    let _ = file.write_all(&line);
}

fn handle_request(
    state: &mut RequestState,
    raw_line: &str,
    fields: &[&str],
    scratch: &mut Scratch<u32>,
    expand_out: &mut Vec<u8>,
    reply: &mut Vec<u8>,
    diff_log: Option<&str>,
) -> bool {
    reply.clear();
    match fields {
        ["reset"] => {
            *state = RequestState::default();
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["scope", key] => {
            let Some(id) = key.parse::<u32>().ok() else {
                return false;
            };
            if state.scopes.contains_key(&id) {
                return false;
            }
            state.scopes.insert(id, RequestScope::default());
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["var", key, name, value] => {
            let (Some(id), Some(n), Some(v)) =
                (key.parse::<u32>().ok(), decode_hex(name), decode_hex(value))
            else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.values.push((n, ScopeValue::Text(v)));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["time", key, name, seconds] => {
            let (Some(id), Some(n), Some(s)) = (
                key.parse::<u32>().ok(),
                decode_hex(name),
                seconds.parse::<i64>().ok(),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.values.push((n, ScopeValue::Time(s)));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["env", key, name, value] => {
            let (Some(id), Some(n), Some(v)) =
                (key.parse::<u32>().ok(), decode_hex(name), decode_hex(value))
            else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.environ.push((n, v));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["loop", key, kind, items @ ..] => {
            let (Some(id), Some(k), Some(rows)) = (
                key.parse::<u32>().ok(),
                parse_loop_kind(kind),
                parse_row_items(state, items),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.rows.push((k, rows));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["loop-sort", key, kind, order, reversed, items @ ..] => {
            let (Some(id), Some(k), Some(ord), Some(rev), Some(rows)) = (
                key.parse::<u32>().ok(),
                parse_loop_kind(kind),
                parse_order(order),
                parse_bool(reversed),
                parse_row_items(state, items),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            let sort = SortCriteria {
                order: ord,
                direction: if rev {
                    SortDirection::Descending
                } else {
                    SortDirection::Ascending
                },
            };
            sc.sorted.push(((k, sort), rows));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["loop-rebase", kind, caller, row, combined] => {
            let (Some(_), Some(c), Some(r), Some(m)) = (
                parse_loop_kind(kind),
                caller.parse::<u32>().ok(),
                row.parse::<u32>().ok(),
                combined.parse::<u32>().ok(),
            ) else {
                return false;
            };
            if !state.scopes.contains_key(&c)
                || !state.scopes.contains_key(&r)
                || !state.scopes.contains_key(&m)
            {
                return false;
            }
            reply.extend_from_slice(b"outside ");
            encode_hex(b"loop-rebase", reply);
            reply.push(b'\n');
            true
        }
        ["objects", key, session, window, pane] => {
            let (Some(id), Some(s), Some(w), Some(p)) = (
                key.parse::<u32>().ok(),
                parse_bool(session),
                parse_bool(window),
                parse_bool(pane),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.has_session = s;
            sc.has_window = w;
            sc.has_pane = p;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["exists", key, kind, name] => {
            let (Some(id), Some(k), Some(n)) = (
                key.parse::<u32>().ok(),
                parse_object_kind(kind),
                decode_hex(name),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.names.push((k, n));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["index", key, index] => {
            let (Some(id), Some(idx)) = (key.parse::<u32>().ok(), index.parse::<u32>().ok()) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.index = idx;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["window-option", key, name, value] => {
            let (Some(id), Some(n), Some(v)) =
                (key.parse::<u32>().ok(), decode_hex(name), decode_hex(value))
            else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.options.push((n, v));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["terminal", key, ready] => {
            let (Some(id), Some(term)) = (key.parse::<u32>().ok(), parse_bool(ready)) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.terminal = term;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["client", key, kind, name, value] => {
            let (Some(id), Some(q), Some(n), Some(v)) = (
                key.parse::<u32>().ok(),
                parse_client_query(kind),
                decode_hex(name),
                decode_hex(value),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.client.push(((q, n), v));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["theme", key, index, colour] => {
            let (Some(id), Some(idx), Some(col)) = (
                key.parse::<u32>().ok(),
                index.parse::<u32>().ok(),
                colour.parse::<i32>().ok(),
            ) else {
                return false;
            };
            let Some(sc) = state.scopes.get_mut(&id) else {
                return false;
            };
            sc.theme.push((idx, col));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["glob", fold, pattern, input, found] => {
            let (Some(f), Some(p), Some(t), Some(hit)) = (
                parse_bool(fold),
                decode_hex(pattern),
                decode_hex(input),
                parse_bool(found),
            ) else {
                return false;
            };
            state.glob.push(((f, p, t), hit));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["flags", mask] => {
            let Some(flags) = mask.parse::<u8>().ok().and_then(Flags::from_mask) else {
                return false;
            };
            state.flags = flags;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["now", seconds] => {
            let Some(sec) = seconds.parse::<i64>().ok() else {
                return false;
            };
            state.now = sec;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["zone", offset, name] => {
            let (Some(off), Some(abbr)) = (offset.parse::<i64>().ok(), decode_hex(name)) else {
                return false;
            };
            state.zone = Some((off, abbr));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["origin", millis] => {
            let Some(ms) = millis.parse::<u64>().ok() else {
                return false;
            };
            state.origin = ms;
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["width", start, stop, amount] => {
            let (Some(first), Some(last), Some(cols)) = (
                parse_nat_u32(start),
                parse_nat_u32(stop),
                parse_nat_u32(amount),
            ) else {
                return false;
            };
            if first > last || cols > 255 {
                return false;
            }
            state.widths.push((first, last, cols));
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["character", point, lower, upper, classes] => {
            let (Some(pt), Some(lo), Some(hi), Some(cls)) = (
                parse_nat_u32(point),
                parse_nat_u32(lower),
                parse_nat_u32(upper),
                parse_nat_u32(classes),
            ) else {
                return false;
            };
            state.characters.insert(
                pt,
                CharacterInfo {
                    lower: lo,
                    upper: hi,
                    classes: cls,
                },
            );
            reply.extend_from_slice(b"ok\n");
            true
        }
        ["expand", key, format_hex] => {
            let (Some(id), Some(format_bytes)) = (key.parse::<u32>().ok(), decode_hex(format_hex))
            else {
                return false;
            };
            if !state.scopes.contains_key(&id) {
                return false;
            }
            let Ok(template) = Template::compile(&format_bytes) else {
                reply.extend_from_slice(b"outside ");
                encode_hex(b"compile limit", reply);
                reply.push(b'\n');
                return true;
            };
            match expand(&template, state, id, state.flags, scratch, expand_out) {
                Ok(ExpandOutcome::Done(report)) => {
                    if report.fixes.is_empty() {
                        reply.extend_from_slice(b"ok ");
                        encode_hex(expand_out, reply);
                        reply.push(b'\n');
                    } else {
                        let quirks: Vec<&str> = report
                            .fixes
                            .iter()
                            .map(multiplexer_format::Fix::id)
                            .collect();
                        if let Some(log_path) = diff_log {
                            log_difference(log_path, raw_line, &quirks);
                        }
                        let reason = quirks.join(",");
                        reply.extend_from_slice(b"outside ");
                        encode_hex(reason.as_bytes(), reply);
                        reply.push(b'\n');
                    }
                }
                Ok(ExpandOutcome::NeedFacts { .. }) => {
                    reply.extend_from_slice(b"outside ");
                    encode_hex(b"pane fact", reply);
                    reply.push(b'\n');
                }
                Err(ExpandError::Outside(reason)) => {
                    reply.extend_from_slice(b"outside ");
                    encode_hex(reason.message().as_bytes(), reply);
                    reply.push(b'\n');
                }
                Err(ExpandError::StepLimitExceeded { .. }) => {
                    reply.extend_from_slice(b"outside ");
                    encode_hex(b"step limit", reply);
                    reply.push(b'\n');
                }
                Err(ExpandError::CompileLimitExceeded(_)) => {
                    reply.extend_from_slice(b"outside ");
                    encode_hex(b"compile limit", reply);
                    reply.push(b'\n');
                }
                Err(ExpandError::OutputLimitExceeded { .. } | ExpandError::BufferOverflow) => {
                    reply.extend_from_slice(b"outside ");
                    encode_hex(b"output limit", reply);
                    reply.push(b'\n');
                }
            }
            true
        }
        _ => false,
    }
}

fn main() -> ExitCode {
    let diff_log = env::var("MUX_DIFFERENCES_LOG")
        .ok()
        .filter(|path| !path.is_empty());
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut state = RequestState::default();
    let mut scratch = Scratch::new();
    let mut expand_out = Vec::new();
    let mut reply = Vec::new();
    let mut line = String::new();

    loop {
        line.clear();
        let read = match reader.read_line(&mut line) {
            Ok(count) => count,
            Err(error) => {
                eprintln!("stdin read error: {error}");
                return ExitCode::from(1);
            }
        };
        if read == 0 {
            return ExitCode::SUCCESS;
        }
        let trimmed = line.trim_ascii();
        let fields: Vec<&str> = trimmed.split(' ').filter(|word| !word.is_empty()).collect();
        if !handle_request(
            &mut state,
            trimmed,
            &fields,
            &mut scratch,
            &mut expand_out,
            &mut reply,
            diff_log.as_deref(),
        ) {
            reply.clear();
            reply.extend_from_slice(b"bad\n");
        }
        if let Err(error) = writer.write_all(&reply).and_then(|()| writer.flush()) {
            eprintln!("stdout write error: {error}");
            return ExitCode::from(1);
        }
    }
}
