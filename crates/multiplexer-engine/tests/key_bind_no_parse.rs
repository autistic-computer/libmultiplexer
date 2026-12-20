use std::alloc::System;

use multiplexer_engine::{
    Caller, ClientKind, ClientPeer, CompletionOutcome, Engine, Input, KeyCode, KeyParse, Output,
    ReplyKind, RequestKind, TerminalFeatures,
};
use multiplexer_lang::{ParseContext, ParseEnv, parse_string};
use multiplexer_state::{ClientId, Limits, SessionId};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

fn parse_key(name: &[u8]) -> KeyCode {
    let KeyParse::Key(code) = KeyCode::parse(name) else {
        panic!("invalid test key {:?}", String::from_utf8_lossy(name));
    };
    code
}

fn setup_bound_client(command: &[u8]) -> (Engine, ClientId, Output) {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 32,
        panes: 32,
        panes_per_window: 8,
        queue_depth: 32,
    };
    let mut engine = Engine::try_new(limits).unwrap();
    let mut output = Output::new();
    engine.submit(
        0,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"new-session", b"-d", b"-s", b"s0", b"cat", b"-"],
        },
        &mut output,
    );
    let req_id = output
        .requests()
        .iter()
        .find(|req| matches!(req.kind, RequestKind::StartPane { .. }))
        .unwrap()
        .id;
    output.clear();
    engine.submit(
        1,
        Input::Completion {
            request: req_id,
            outcome: CompletionOutcome::Started { pid: 1_000 },
        },
        &mut output,
    );
    output.clear();
    engine.submit(
        2,
        Input::ClientConnected {
            name: b"t0",
            tty: b"/dev/pts/0",
            kind: ClientKind::Terminal,
            session: Some(SessionId::new(0)),
            width: 80,
            height: 24,
            features: TerminalFeatures::UTF8,
            peer: ClientPeer::ServerOwner,
        },
        &mut output,
    );
    let client = match output.replies().first().map(|r| &r.kind) {
        Some(ReplyKind::ClientConnected { client }) => *client,
        other => panic!("expected ClientConnected, got {other:?}"),
    };
    output.clear();
    engine.submit(
        3,
        Input::Command {
            client: None,
            caller: Caller::empty(),
            arguments: &[b"bind-key", b"-n", b"a", command],
        },
        &mut output,
    );
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );
    output.clear();
    (engine, client, output)
}

#[test]
fn warm_typed_key_binding_runs_without_reparsing() {
    let binding_cmd = b"has-session -t s0";
    let (mut engine, client, mut output) = setup_bound_client(binding_cmd);
    let key_a = parse_key(b"a");

    for step in 0..8_u64 {
        output.clear();
        engine.submit(
            100 + step * 20,
            Input::KeyInput { client, key: key_a },
            &mut output,
        );
        assert_eq!(
            output.replies()[0].kind,
            ReplyKind::Ok { lines: Vec::new() }
        );
    }

    let parse_region = Region::new(GLOBAL);
    let mut env = ParseEnv::new();
    let parsed = parse_string(&ParseContext::empty(), &mut env, binding_cmd);
    assert!(parsed.result.is_ok());
    let parse_stats = parse_region.change();
    assert!(parse_stats.allocations > 0);

    let key_region = Region::new(GLOBAL);
    output.clear();
    engine.submit(1_000, Input::KeyInput { client, key: key_a }, &mut output);
    let key_stats = key_region.change();
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    let text_region = Region::new(GLOBAL);
    output.clear();
    engine.submit(
        1_020,
        Input::CommandText {
            client: Some(client),
            caller: Caller::empty(),
            text: binding_cmd,
        },
        &mut output,
    );
    let text_stats = text_region.change();
    assert_eq!(
        output.replies()[0].kind,
        ReplyKind::Ok { lines: Vec::new() }
    );

    assert!(
        key_stats.allocations < parse_stats.allocations,
        "warm typed key used {} allocs vs {} for parse_string alone (CommandText used {})",
        key_stats.allocations,
        parse_stats.allocations,
        text_stats.allocations
    );
    assert!(
        key_stats.allocations + parse_stats.allocations <= text_stats.allocations,
        "warm typed key used {} allocs, parse alone used {}, CommandText used {}",
        key_stats.allocations,
        parse_stats.allocations,
        text_stats.allocations
    );
}
