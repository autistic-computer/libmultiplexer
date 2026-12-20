#![warn(
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::undocumented_unsafe_blocks
)]

mod engine_mode;
mod parse;

use std::env;
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use multiplexer_modes::tree::{
    AfterCommands, CallerRequest, ClientDetachMode, CustomizeRequest, KeyOutcome, PromptKind,
    RebuildOutcome, Tree, TreeFix, TreeView,
};

use parse::{Step, parse_case};

struct RunState {
    closed: bool,
    chosen: Option<(Vec<u8>, Vec<u8>)>,
    commands: Vec<Vec<u8>>,
    requests: Vec<String>,
    messages: Vec<Vec<u8>>,
    snapshots: Vec<TreeView>,
    width: u32,
    height: u32,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let engine_mode = match args.next().as_deref() {
        None => false,
        Some("--engine") if args.next().is_none() => true,
        Some(other) => return Err(format!("unexpected argument: {other}")),
    };
    let stdin = io::stdin();
    let lines: Vec<String> = stdin
        .lock()
        .lines()
        .collect::<Result<_, _>>()
        .map_err(|err| format!("reading stdin: {err}"))?;
    if engine_mode {
        return engine_mode::run_engine_mode(&lines);
    }
    let input = parse_case(&lines)?;
    let width = input.config.width;
    let height = input.config.height;
    let mut tree = Tree::try_new(input.config).map_err(|err| err.to_string())?;
    let initial_status = tree
        .rebuild(input.items, input.mark)
        .map_err(|err| err.to_string())?;
    if initial_status == RebuildOutcome::FilterNoMatches
        && let Some(unfiltered) = input.unfiltered_items
    {
        tree.rebuild_unfiltered(unfiltered, input.mark)
            .map_err(|err| err.to_string())?;
    }
    let mut state = RunState {
        closed: false,
        chosen: None,
        commands: Vec::new(),
        requests: Vec::new(),
        messages: Vec::new(),
        snapshots: Vec::new(),
        width,
        height,
    };
    for step in input.steps {
        execute_step(&mut tree, &mut state, step)?;
    }
    let mut out = io::stdout().lock();
    write_report(&mut out, &tree, &state).map_err(|err| format!("writing stdout: {err}"))
}

fn execute_step(tree: &mut Tree, state: &mut RunState, step: Step) -> Result<(), String> {
    match step {
        Step::Key(code) => {
            if !state.closed {
                let outcome = tree.key(code);
                record_outcome(state, outcome);
            }
        }
        Step::Prompt(bytes) => {
            if !state.closed {
                let outcome = tree
                    .answer_prompt(Some(&bytes))
                    .map_err(|err| err.to_string())?;
                record_outcome(state, outcome);
            }
        }
        Step::PromptCancel => {
            if !state.closed {
                let outcome = tree.answer_prompt(None).map_err(|err| err.to_string())?;
                record_outcome(state, outcome);
            }
        }
        Step::Rebuild(items) => {
            if !state.closed {
                let _ = tree.rebuild(items, None).map_err(|err| err.to_string())?;
            }
        }
        Step::Unfiltered(items) => {
            if !state.closed {
                tree.rebuild_unfiltered(items, None)
                    .map_err(|err| err.to_string())?;
            }
        }
        Step::Resize(width, height) => {
            state.width = width;
            state.height = height;
            tree.resize(width, height).map_err(|err| err.to_string())?;
        }
        Step::Snapshot => {
            state.snapshots.push(tree.view(state.width, state.height));
        }
    }
    Ok(())
}

fn record_outcome(state: &mut RunState, outcome: KeyOutcome) {
    match outcome {
        KeyOutcome::Unchanged
        | KeyOutcome::Changed
        | KeyOutcome::NeedsRebuild
        | KeyOutcome::Prompt(_)
        | KeyOutcome::Confirm(_) => {}
        KeyOutcome::Closed => state.closed = true,
        KeyOutcome::Chosen {
            target, command, ..
        } => {
            state.closed = true;
            state.chosen = Some((target, command.clone()));
            if !command.is_empty() {
                state.commands.push(command);
            }
        }
        KeyOutcome::RunCommands { commands, after } => {
            state.commands.extend(commands);
            if after == AfterCommands::Close {
                state.closed = true;
            }
        }
        KeyOutcome::Request(req) => state.requests.push(format_request(&req)),
        KeyOutcome::Message(msg) => state.messages.push(msg),
    }
}

fn format_request(req: &CallerRequest) -> String {
    match req {
        CallerRequest::SetMarked(id) => format!("set_marked\t{}", id.raw()),
        CallerRequest::ClearMarked => "clear_marked".to_owned(),
        CallerRequest::SwapWindows { current, other } => {
            format!("swap_windows\t{}\t{}", current.raw(), other.raw())
        }
        CallerRequest::KillTreeItems(ids) => format!("kill_tree\t{}", join_ids(ids)),
        CallerRequest::DeleteBuffers(ids) => format!("delete_buffers\t{}", join_ids(ids)),
        CallerRequest::EditBuffer(id) => format!("edit_buffer\t{}", id.raw()),
        CallerRequest::DetachClients { ids, mode } => {
            let kind = match mode {
                ClientDetachMode::Detach => "detach",
                ClientDetachMode::DetachKill => "detach_kill",
                ClientDetachMode::Suspend => "suspend",
            };
            format!("detach_clients\t{kind}\t{}", join_ids(ids))
        }
        CallerRequest::Customize(creq) => format_customize_request(creq),
    }
}

fn format_customize_request(req: &CustomizeRequest) -> String {
    match req {
        CustomizeRequest::ToggleOptionFlag { name, scope } => {
            format!("customize_toggle_flag\t{}\t{scope:?}", encode_hex(name))
        }
        CustomizeRequest::CycleOptionChoice { name, scope } => {
            format!("customize_cycle_choice\t{}\t{scope:?}", encode_hex(name))
        }
        CustomizeRequest::SetOption {
            name, scope, value, ..
        } => format!(
            "customize_set_option\t{}\t{scope:?}\t{}",
            encode_hex(name),
            encode_hex(value)
        ),
        CustomizeRequest::RenameArrayKey {
            name,
            old_key,
            new_key,
            ..
        } => format!(
            "customize_rename_array\t{}\t{}\t{}",
            encode_hex(name),
            encode_hex(old_key),
            encode_hex(new_key)
        ),
        CustomizeRequest::AddUserOption { name, value, .. } => format!(
            "customize_add_option\t{}\t{}",
            encode_hex(name),
            encode_hex(value)
        ),
        CustomizeRequest::SetEnvironment { name, value, .. } => format!(
            "customize_set_env\t{}\t{}",
            encode_hex(name),
            encode_hex(value)
        ),
        CustomizeRequest::AddEnvironment { name, value, .. } => format!(
            "customize_add_env\t{}\t{}",
            encode_hex(name),
            value.as_deref().map_or_else(|| "-".to_owned(), encode_hex)
        ),
        CustomizeRequest::ToggleKeyRepeat { table, key } => format!(
            "customize_toggle_repeat\t{}\t{}",
            encode_hex(table),
            key.raw()
        ),
        CustomizeRequest::SetKeyCommand {
            table,
            key,
            command,
        } => format_key_value_req("customize_set_key_cmd", table, key.raw(), command),
        CustomizeRequest::SetKeyNote { table, key, note } => {
            format_key_value_req("customize_set_key_note", table, key.raw(), note)
        }
        CustomizeRequest::AddKeyBinding {
            table,
            key,
            command,
        } => format_key_value_req("customize_add_key", table, key.raw(), command),
        CustomizeRequest::ResetItems(ids) => format!("customize_reset\t{}", join_ids(ids)),
        CustomizeRequest::UnsetItems(ids) => format!("customize_unset\t{}", join_ids(ids)),
        CustomizeRequest::ChangeItems { reset, unset } => {
            format!("customize_change\t{}\t{}", join_ids(reset), join_ids(unset))
        }
        CustomizeRequest::OpenEditor(_) => "customize_open_editor".to_owned(),
    }
}

fn format_key_value_req(kind: &str, table: &[u8], key: u64, value: &[u8]) -> String {
    format!(
        "{kind}\t{}\t{key}\t{}",
        encode_hex(table),
        encode_hex(value)
    )
}

fn write_report(out: &mut impl Write, tree: &Tree, state: &RunState) -> io::Result<()> {
    writeln!(out, "closed\t{}", u8::from(state.closed))?;
    if let Some((target, command)) = &state.chosen {
        writeln!(
            out,
            "chosen\t{}\t{}",
            encode_hex(target),
            encode_hex(command)
        )?;
    }
    writeln!(out, "commands\t{}", state.commands.len())?;
    for cmd in &state.commands {
        writeln!(out, "cmd\t{}", encode_hex(cmd))?;
    }
    writeln!(out, "requests\t{}", state.requests.len())?;
    for req in &state.requests {
        writeln!(out, "request\t{req}")?;
    }
    writeln!(out, "messages\t{}", state.messages.len())?;
    for msg in &state.messages {
        writeln!(out, "message\t{}", encode_hex(msg))?;
    }
    if let Some(prompt) = tree.pending_prompt() {
        let kind = match prompt.kind {
            PromptKind::Search => "search",
            PromptKind::Filter => "filter",
            PromptKind::Command => "command",
            PromptKind::CustomizeEdit => "customize",
        };
        writeln!(
            out,
            "prompt\t{kind}\t{}\t{}",
            encode_hex(&prompt.label),
            encode_hex(&prompt.initial)
        )?;
    }
    writeln!(out, "snapshots\t{}", state.snapshots.len())?;
    for view in &state.snapshots {
        writeln!(out, "snapshot_begin")?;
        write_view(out, view)?;
        writeln!(out, "snapshot_end")?;
    }
    writeln!(out, "final_view_begin")?;
    let final_view = tree.view(state.width, state.height);
    write_view(out, &final_view)?;
    writeln!(out, "final_view_end")?;
    log_applied_fixes(&state.snapshots, &final_view);
    Ok(())
}

fn log_applied_fixes(snapshots: &[TreeView], final_view: &TreeView) {
    let Some(path) = env::var_os("MUX_DIFFERENCES_LOG").filter(|val| !val.is_empty()) else {
        return;
    };
    let mut seen: Vec<TreeFix> = Vec::new();
    for view in snapshots.iter().chain(std::iter::once(final_view)) {
        if let Some(fix) = view.fix
            && !seen.contains(&fix)
        {
            seen.push(fix);
        }
    }
    if seen.is_empty() {
        return;
    }
    let mut line = String::from("{\"quirks\":[");
    for (idx, fix) in seen.iter().enumerate() {
        if idx > 0 {
            line.push(',');
        }
        line.push('"');
        line.push_str(fix.quirk_id());
        line.push('"');
    }
    line.push_str("]}\n");
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => {
            if let Err(err) = file.write_all(line.as_bytes()) {
                eprintln!("differences log write error: {err}");
            }
        }
        Err(err) => eprintln!("differences log open error: {err}"),
    }
}

fn write_view(out: &mut impl Write, view: &TreeView) -> io::Result<()> {
    writeln!(out, "tree_height\t{}", view.tree_height)?;
    writeln!(out, "offset\t{}", view.offset)?;
    let current_rel = view.rows.iter().position(|row| row.is_current);
    match current_rel {
        Some(pos) => writeln!(out, "current_row\t{pos}")?,
        None => writeln!(out, "current_row\t-")?,
    }
    match view.preview_box {
        Some(rect) => writeln!(
            out,
            "preview_box\t{}\t{}\t{}\t{}",
            rect.x, rect.y, rect.width, rect.height
        )?,
        None => writeln!(out, "preview_box\tnone")?,
    }
    match view.preview_inner {
        Some(rect) => writeln!(
            out,
            "preview_inner\t{}\t{}\t{}\t{}",
            rect.x, rect.y, rect.width, rect.height
        )?,
        None => writeln!(out, "preview_inner\tnone")?,
    }
    match &view.preview_title {
        Some(title) => writeln!(out, "preview_title\t{}", encode_hex(title))?,
        None => writeln!(out, "preview_title\tnone")?,
    }
    match view.preview_scroll {
        Some(scroll) => writeln!(
            out,
            "preview_scroll\t{}\t{}\t{}\t{}\t{}\t{}",
            scroll.start,
            scroll.end,
            scroll.total,
            scroll.offset,
            u8::from(scroll.has_left),
            u8::from(scroll.has_right)
        )?,
        None => writeln!(out, "preview_scroll\tnone")?,
    }
    match view.fix {
        Some(fix) => writeln!(out, "fix\t{}", fix.quirk_id())?,
        None => writeln!(out, "fix\tnone")?,
    }
    writeln!(out, "rows\t{}", view.rows.len())?;
    for row in &view.rows {
        writeln!(
            out,
            "row\t{}\t{}\t{}\t{}",
            row.line_index,
            u8::from(row.is_current),
            u8::from(row.tagged),
            encode_hex(&row.rendered)
        )?;
    }
    Ok(())
}

fn join_ids(ids: &[multiplexer_modes::tree::ItemId]) -> String {
    let mut out = String::new();
    for (idx, id) in ids.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&id.raw().to_string());
    }
    out
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}
