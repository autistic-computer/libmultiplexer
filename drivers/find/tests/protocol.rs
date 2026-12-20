use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".to_owned();
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

fn run_driver(input: &[u8], diff_log: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_find-driver"));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("MUX_DIFFERENCES_LOG");
    if let Some(path) = diff_log {
        cmd.env("MUX_DIFFERENCES_LOG", path);
    }
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn fnmatch_protocol_and_bad_lines() {
    let mut input = Vec::new();
    input.extend_from_slice(
        b"fnmatch - -\nfnmatch 3f3f c3a9\nfnmatch 5bceb12dcf895d ceb2\nfnmatch zz 61\nfnmatch 61\nfnmatch 61 61 61\n\nbogus\nunknown 1 2\nreset extra\nsession 0\nresolve bogus 0 -\n",
    );
    input.extend_from_slice(b"fnmatch 2a");
    for _ in 0..114 {
        input.extend_from_slice(b"5b");
    }
    input.push(b' ');
    for _ in 0..114 {
        input.extend_from_slice(b"5b");
    }
    input.extend_from_slice(b"78\nfnmatch 61 61\n");

    let output = run_driver(&input, None);
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        b"match\nmatch\nnomatch\nbad\nbad\nbad\nbad\nbad\nbad\nbad\nbad\nbad\nbad\nmatch\n"
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn snapshot_resolve_protocol_and_differences_log() {
    let log_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("find-differences.jsonl");
    let _ = fs::remove_file(&log_path);

    let script = [
        "reset".to_owned(),
        format!("session 0 {} 1 1 0", hex(b"s0")),
        format!("window 0 {} 80 24 0 off", hex(b"w0")),
        format!("pane 0 0 0 0 80 24 1 {} 1", hex(b"/dev/pts/0")),
        "active 0 0".to_owned(),
        "lastp 0".to_owned(),
        "zorder 0 0".to_owned(),
        format!("window 1 {} 80 24 0 off", hex(b"w1")),
        format!("pane 1 1 0 0 80 24 2 {} 1", hex(b"/dev/pts/1")),
        "active 1 1".to_owned(),
        "lastp 1".to_owned(),
        "zorder 1 1".to_owned(),
        "link 0 0 0".to_owned(),
        "link 0 1 1".to_owned(),
        "current 0 0".to_owned(),
        "lastw 0 1".to_owned(),
        format!(
            "client {} {} 0 1 0 none",
            hex(b"/dev/pts/9"),
            hex(b"/dev/pts/9")
        ),
        "unmarked".to_owned(),
        "context 0".to_owned(),
        "bogus line".to_owned(),
        format!("resolve pane 0 {}", hex(b"s0:1.%1")),
        format!("resolve pane 0 {}", hex(b"@")),
        format!("resolve session 0 {}", hex(b"{active}")),
        format!("resolve pane 64 {}", hex(b"s0:1.%0")),
        format!("resolve pane 0 {}", hex(b"{mouse}")),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(script.as_bytes(), Some(&log_path));
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let expected_stdout = [
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "bad",
        "found $0 0:1 @1 %1 1",
        "found $0 0:0 @0 %0 -1",
        "found $0 0:0 @0 %0 -1",
        &format!("failed 0 {} $0 0:1 @1 - 1", hex(b"can't find pane: %0")),
        &format!("failed 1 {} - - - - -1", hex(b"no mouse target")),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected_stdout);

    let logged = fs::read_to_string(&log_path).unwrap();
    let sig = "c=$0|m=-|s=$0:0:[0@0,1@1]|w=@0:0:off:%0:[%0],@1:0:off:%1:[%1]";
    let expected_log = [
        format!(
            "{{\"state\":0,\"state_sig\":\"{sig}\",\"kind\":\"pane\",\"flags\":0,\"target\":\"{}\",\"request\":\"resolve pane 0 {}\",\"quirks\":[\"find.active-session-unset\"],\"facts\":{{\"client_session\":\"$0\",\"current_index\":0,\"current_window\":\"@0\",\"active_pane\":\"%0\"}}}}",
            hex(b"@"),
            hex(b"@"),
        ),
        format!(
            "{{\"state\":0,\"state_sig\":\"{sig}\",\"kind\":\"session\",\"flags\":0,\"target\":\"{}\",\"request\":\"resolve session 0 {}\",\"quirks\":[\"find.active-session-unset\"],\"facts\":{{\"client_session\":\"$0\",\"current_index\":0,\"current_window\":\"@0\",\"active_pane\":\"%0\"}}}}",
            hex(b"{active}"),
            hex(b"{active}"),
        ),
        format!(
            "{{\"state\":0,\"state_sig\":\"{sig}\",\"kind\":\"pane\",\"flags\":64,\"target\":\"{}\",\"request\":\"resolve pane 64 {}\",\"quirks\":[\"find.canfail-partial-state\"],\"facts\":{{\"scope\":\"window\",\"session\":\"$0\",\"link_index\":1,\"window\":\"@1\",\"session_current_index\":0,\"session_current_window\":\"@0\",\"foreign_pane\":\"%0\",\"foreign_window\":\"@0\",\"pane_part_hex\":\"{}\"}}}}",
            hex(b"s0:1.%0"),
            hex(b"s0:1.%0"),
            hex(b"%0"),
        ),
    ]
    .join("\n")
        + "\n";
    assert_eq!(logged, expected_log);
}

fn run_check_find_fixes(report: &Path, log: &Path) -> Output {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    Command::new("python3")
        .arg(repo_root.join("tools/check-find-fixes"))
        .arg(report)
        .arg("--differences-log")
        .arg(log)
        .output()
        .unwrap()
}

#[test]
fn check_find_fixes_accepts_exact_shapes_and_rejects_altered_mismatches() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let log_path = tmp.join("check-find-fixes.jsonl");
    let _ = fs::remove_file(&log_path);

    let script = [
        "reset".to_owned(),
        format!("session 0 {} 1 2 0", hex(b"s0")),
        format!("session 1 {} 0 1 0", hex(b"s1")),
        format!("window 0 {} 80 24 0 off", hex(b"w0")),
        format!("pane 0 0 0 0 80 24 1 {} 1", hex(b"/dev/pts/0")),
        "active 0 0".to_owned(),
        "lastp 0".to_owned(),
        "zorder 0 0".to_owned(),
        format!("window 1 {} 80 24 0 off", hex(b"w1")),
        format!("pane 1 1 0 0 80 24 2 {} 1", hex(b"/dev/pts/1")),
        "active 1 1".to_owned(),
        "lastp 1".to_owned(),
        "zorder 1 1".to_owned(),
        format!("window 2 {} 80 24 0 off", hex(b"w2")),
        format!("pane 2 2 0 0 80 24 3 {} 1", hex(b"/dev/pts/2")),
        "active 2 2".to_owned(),
        "lastp 2".to_owned(),
        "zorder 2 2".to_owned(),
        "link 0 0 0".to_owned(),
        "link 0 1 1".to_owned(),
        "current 0 0".to_owned(),
        "lastw 0 1".to_owned(),
        "link 1 0 2".to_owned(),
        "current 1 0".to_owned(),
        "lastw 1".to_owned(),
        format!(
            "client {} {} 0 1 0 none",
            hex(b"/dev/pts/9"),
            hex(b"/dev/pts/9")
        ),
        "unmarked".to_owned(),
        "context 0".to_owned(),
        format!("resolve pane 0 {}", hex(b"@")),
        format!("resolve pane 64 {}", hex(b"s0:1.%0")),
        format!("resolve pane 64 {}", hex(b"s0:.%2")),
    ]
    .join("\n")
        + "\n";

    let drv = run_driver(script.as_bytes(), Some(&log_path));
    assert!(drv.status.success());

    let valid_report_path = tmp.join("check-find-fixes-valid.json");
    let setup = r#"[
        ["new-session", "-d", "-s", "s0", "-n", "w0", "-x", "80", "-y", "24"],
        ["new-window", "-d", "-t", "$0:1", "-n", "w1"],
        ["new-session", "-d", "-s", "s1", "-n", "w2", "-x", "80", "-y", "24"]
    ]"#;
    let valid_report = format!(
        r#"{{
  "compared": 3,
  "server_gone": [],
  "state_invariant_failures": [],
  "mismatches": [
    {{
      "state_index": 0,
      "setup": {setup},
      "current": "$0",
      "probe_kind": "pane",
      "target": {{"text": "@", "hex": "{t_at}"}},
      "tmux": {{"ok": true, "session": null, "window": "@0", "index": 0, "pane": "%0"}},
      "model": {{"kind": "found", "s": "$0", "link": "$0:0", "w": "@0", "p": "%0", "idx": -1}}
    }},
    {{
      "state_index": 0,
      "setup": {setup},
      "current": "$0",
      "probe_kind": "canfail",
      "target": {{"text": "s0:1.%0", "hex": "{t_win}"}},
      "tmux": {{"ok": true, "session": "$0", "window": "@1", "index": 1, "pane": "%0"}},
      "model": {{"kind": "failed", "reported": 0, "message": "can't find pane: %0", "message_hex": "{m_win}", "s": "$0", "link": "$0:1", "w": "@1", "p": null, "idx": 1}}
    }},
    {{
      "state_index": 0,
      "setup": {setup},
      "current": "$0",
      "probe_kind": "canfail",
      "target": {{"text": "s0:.%2", "hex": "{t_sess}"}},
      "tmux": {{"ok": true, "session": "$0", "window": "@0", "index": 0, "pane": "%2"}},
      "model": {{"kind": "failed", "reported": 0, "message": "can't find pane: %2", "message_hex": "{m_sess}", "s": "$0", "link": null, "w": null, "p": null, "idx": -1}}
    }}
  ]
}}"#,
        t_at = hex(b"@"),
        t_win = hex(b"s0:1.%0"),
        m_win = hex(b"can't find pane: %0"),
        t_sess = hex(b"s0:.%2"),
        m_sess = hex(b"can't find pane: %2"),
    );
    fs::write(&valid_report_path, valid_report).unwrap();
    let valid_out = run_check_find_fixes(&valid_report_path, &log_path);
    assert!(
        valid_out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&valid_out.stdout),
        String::from_utf8_lossy(&valid_out.stderr)
    );
    assert_eq!(
        String::from_utf8(valid_out.stdout).unwrap(),
        "FIX find.active-session-unset 1\nFIX find.canfail-partial-state 2\ntotals: 3 compared, 3 recorded fixes, 0 failures\n"
    );

    let wrong_flags_path = tmp.join("check-find-fixes-wrong-flags.json");
    let wrong_flags_report = format!(
        r#"{{
  "compared": 1,
  "server_gone": [],
  "state_invariant_failures": [],
  "mismatches": [
    {{
      "state_index": 0,
      "setup": {setup},
      "current": "$0",
      "probe_kind": "canfail",
      "target": {{"text": "@", "hex": "{t_at}"}},
      "tmux": {{"ok": true, "session": null, "window": "@0", "index": 0, "pane": "%0"}},
      "model": {{"kind": "found", "s": "$0", "link": "$0:0", "w": "@0", "p": "%0", "idx": -1}}
    }}
  ]
}}"#,
        t_at = hex(b"@"),
    );
    fs::write(&wrong_flags_path, wrong_flags_report).unwrap();
    let wrong_flags_out = run_check_find_fixes(&wrong_flags_path, &log_path);
    assert_eq!(wrong_flags_out.status.code(), Some(1));

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let rejected_out = run_check_find_fixes(
        &repo_root.join("conformance/testdata/find-rejected-fixes.json"),
        &repo_root.join("conformance/testdata/find-rejected-fixes.jsonl"),
    );
    assert_eq!(rejected_out.status.code(), Some(1));
    let rejected_stdout = String::from_utf8(rejected_out.stdout).unwrap();
    assert!(
        rejected_stdout.ends_with("totals: 2 compared, 0 recorded fixes, 2 failures\n"),
        "unexpected stdout: {rejected_stdout}"
    );
}
