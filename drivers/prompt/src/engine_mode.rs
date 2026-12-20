use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, Input, PromptViewBuffer, ReplyKind, TerminalFeatures,
};
use multiplexer_modes::prompt::{DefaultConfirm, KeyMode, PromptFlags, PromptSplit};
use multiplexer_sim::Sim;
use multiplexer_state::{ClientId, Limits};
use multiplexer_text::key::KeyCode;
use multiplexer_view::{Attributes, StatusSpanView};

use crate::{Case, CaseKind, encode_hex, format_outcome};

const SENTINEL: &[u8] = b"__PROMPT_UNSET__";
const SCREEN_WIDTH: u32 = 80;
const SCREEN_HEIGHT: u32 = 24;

pub(crate) fn run_engine_case(case: &Case) -> Result<String, String> {
    let mut sim = create_sim()?;
    let client = setup_session_and_client(&mut sim)?;
    configure_options_and_seeds(&mut sim, client, case)?;
    open_prompt(&mut sim, client, case)?;

    let mut view_buf = PromptViewBuffer::new();
    let has_view = sim
        .engine()
        .build_client_prompt_view(client, sim.now_ms(), 0, &mut view_buf)
        .map_err(|err| format!("build_client_prompt_view failed: {err:?}"))?;
    if !has_view {
        return Err("prompt view absent immediately after opening prompt".to_owned());
    }
    let rendered = render_prompt_line(&view_buf);
    let cursor_col = view_buf.cursor_column();

    for &key in &case.keys {
        let _ = sim.send_key(client, key);
    }

    let outcome = collect_outcome(&mut sim, client, case)?;
    Ok(format!(
        "view {cursor_col} {}\n{outcome}",
        encode_hex(rendered.as_bytes())
    ))
}

fn create_sim() -> Result<Sim, String> {
    let limits = Limits {
        sessions: 8,
        windows: 8,
        links: 16,
        panes: 16,
        panes_per_window: 8,
        queue_depth: 128,
    };
    let mut sim = Sim::try_new(limits).map_err(|err| err.to_string())?;
    sim.advance_ms(1_700_000_000_000);
    Ok(sim)
}

fn setup_session_and_client(sim: &mut Sim) -> Result<ClientId, String> {
    run_checked(
        sim,
        None,
        &[
            b"new-session",
            b"-d",
            b"-s",
            b"inner",
            b"-x",
            b"80",
            b"-y",
            b"24",
            b"sleep 300",
        ],
    )?;
    let step = sim.submit_input(Input::ClientConnected {
        name: b"client0",
        tty: b"/dev/pts/0",
        kind: ClientKind::Terminal,
        session: None,
        width: SCREEN_WIDTH,
        height: SCREEN_HEIGHT,
        features: TerminalFeatures::UTF8,
        peer: ClientPeer::ServerOwner,
    });
    let client = match step.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => return Err(format!("expected ClientConnected, got {other:?}")),
    };
    run_checked(sim, Some(client), &[b"attach-session", b"-t", b"inner"])?;
    Ok(client)
}

fn configure_options_and_seeds(sim: &mut Sim, client: ClientId, case: &Case) -> Result<(), String> {
    let mode_val: &[u8] = match case.key_mode {
        KeyMode::Emacs => b"emacs",
        KeyMode::Vi => b"vi",
    };
    run_checked(
        sim,
        Some(client),
        &[b"set-option", b"-g", b"status-keys", mode_val],
    )?;
    run_checked(
        sim,
        Some(client),
        &[
            b"set-option",
            b"-g",
            b"word-separators",
            &case.word_separators,
        ],
    )?;
    let limit_str = case.history_limit.to_string();
    run_checked(
        sim,
        Some(client),
        &[
            b"set-option",
            b"-g",
            b"prompt-history-limit",
            limit_str.as_bytes(),
        ],
    )?;
    if let Some(paste) = &case.paste_top {
        run_checked(sim, Some(client), &[b"set-buffer", b"--", paste.as_slice()])?;
    }
    for (htype, hbytes) in &case.history {
        run_checked(
            sim,
            Some(client),
            &[
                b"command-prompt",
                b"-l",
                b"-T",
                htype.as_str().as_bytes(),
                b"-I",
                hbytes.as_slice(),
                b"set-option -g @seed 1",
            ],
        )?;
        let _ = sim.send_key(client, KeyCode::from_raw(0x0d));
    }
    run_checked(
        sim,
        Some(client),
        &[b"set-option", b"-g", b"@result", SENTINEL],
    )
}

fn open_prompt(sim: &mut Sim, _client: ClientId, case: &Case) -> Result<(), String> {
    if case.kind == CaseKind::Confirm {
        let mut argv: Vec<&[u8]> = vec![b"confirm-before", b"-t", b"client0"];
        if case.default_confirm == DefaultConfirm::Yes {
            argv.push(b"-y");
        }
        if let Some(key) = &case.confirm_key {
            argv.push(b"-c");
            argv.push(key.as_slice());
        }
        if let Some(prompts) = &case.prompts {
            argv.push(b"-p");
            argv.push(prompts.as_slice());
        }
        argv.push(b"set-option -g @result CONFIRMED");
        return run_checked(sim, None, &argv);
    }

    let mut argv: Vec<&[u8]> = vec![
        b"command-prompt",
        b"-t",
        b"client0",
        b"-T",
        case.prompt_type.as_str().as_bytes(),
    ];
    if case.flags.contains(PromptFlags::SINGLE) {
        argv.push(b"-1");
    }
    if case.flags.contains(PromptFlags::NUMERIC) {
        argv.push(b"-N");
    }
    if case.flags.contains(PromptFlags::INCREMENTAL) {
        argv.push(b"-i");
    }
    if case.flags.contains(PromptFlags::KEY) {
        argv.push(b"-k");
    }
    if case.flags.contains(PromptFlags::BSPACE_EXIT) {
        argv.push(b"-e");
    }
    if case.split == PromptSplit::Literal {
        argv.push(b"-l");
    }
    if let Some(prompts) = &case.prompts {
        argv.push(b"-p");
        argv.push(prompts.as_slice());
    }
    if let Some(initial) = &case.initial {
        argv.push(b"-I");
        argv.push(initial.as_slice());
    }
    let mut tpl = b"set-option -g @result '".to_vec();
    match &case.template {
        Some(raw) => tpl.extend_from_slice(raw),
        None => tpl.extend_from_slice(b"%%"),
    }
    tpl.push(b'\'');
    argv.push(&tpl);
    run_checked(sim, None, &argv)
}

fn collect_outcome(sim: &mut Sim, client: ClientId, case: &Case) -> Result<String, String> {
    let still_open = sim
        .engine()
        .client_details(client)
        .is_some_and(|details| details.has_prompt);
    let raw_val = read_result_option(sim, client)?;
    let is_incremental = case.flags.contains(PromptFlags::INCREMENTAL);
    if case.kind == CaseKind::Confirm {
        if still_open {
            return Ok("open".to_owned());
        }
        if raw_val == b"CONFIRMED" {
            return Ok("confirmed".to_owned());
        }
        if raw_val == SENTINEL {
            return Ok("declined".to_owned());
        }
        return Err(format!("unexpected confirm @result: {raw_val:?}"));
    }
    if still_open {
        let open_val = if is_incremental && raw_val != SENTINEL {
            raw_val.as_slice()
        } else {
            b""
        };
        return Ok(format_outcome("open", open_val));
    }
    if raw_val == SENTINEL {
        return Ok("cancelled".to_owned());
    }
    Ok(format_outcome("accepted", &raw_val))
}

fn read_result_option(sim: &mut Sim, _client: ClientId) -> Result<Vec<u8>, String> {
    let step = sim.run_list_as(
        None,
        Caller::empty(),
        &[b"show-options", b"-gv", b"@result"],
    );
    match step.replies.last().map(|r| &r.kind) {
        Some(ReplyKind::Ok { lines }) => Ok(lines.first().cloned().unwrap_or_default()),
        other => Err(format!("show-options -gv @result failed: {other:?}")),
    }
}

fn run_checked(sim: &mut Sim, client: Option<ClientId>, argv: &[&[u8]]) -> Result<(), String> {
    let step = sim.run_list_as(client, Caller::empty(), argv);
    match step.replies.first().map(|r| &r.kind) {
        Some(ReplyKind::Ok { .. }) | None => Ok(()),
        other => Err(format!("command failed: {other:?}")),
    }
}

fn render_prompt_line(view: &PromptViewBuffer) -> String {
    let width = view.area_width() as usize;
    let mut cells: Vec<Option<String>> = vec![Some(" ".to_owned()); width];
    draw_spans_to_cells(&mut cells, width, view.draw().span_views());
    let mut out = String::with_capacity(width);
    for cell in cells.into_iter().flatten() {
        out.push_str(&cell);
    }
    out.trim_end_matches(' ').to_owned()
}

fn draw_spans_to_cells<'a>(
    cells: &mut [Option<String>],
    max_w: usize,
    spans: impl Iterator<Item = StatusSpanView<'a>>,
) {
    for span in spans {
        let mut col = span.col as usize;
        if span.style.attrs.contains(Attributes::CHARSET) {
            for &byte in span.text {
                if col >= max_w {
                    break;
                }
                cells[col] = Some(char::from(byte).to_string());
                col += 1;
            }
            continue;
        }
        let s = String::from_utf8_lossy(span.text);
        for ch in s.chars() {
            let w = char_cell_width(ch) as usize;
            if w == 0 {
                if col > 0
                    && col <= max_w
                    && let Some(cell) = &mut cells[col - 1]
                {
                    cell.push(ch);
                }
                continue;
            }
            if col.saturating_add(w) > max_w {
                break;
            }
            cells[col] = Some(ch.to_string());
            if w == 2 && col + 1 < max_w {
                cells[col + 1] = None;
            }
            col += w;
        }
    }
}

fn char_cell_width(ch: char) -> u32 {
    if ch.is_control() {
        return 0;
    }
    if ch.is_ascii() {
        return 1;
    }
    multiplexer_text::width::code_point(ch as u32)
}
