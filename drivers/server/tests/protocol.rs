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

fn run_cmd_line(args: &[&str]) -> String {
    let mut line = String::from("run -");
    for arg in args {
        line.push(' ');
        line.push_str(&hex(arg.as_bytes()));
    }
    line
}

fn run_driver(input: &str, diff_log: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_server-driver"));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("MUX_DIFFERENCES_LOG");
    if let Some(path) = diff_log {
        cmd.env("MUX_DIFFERENCES_LOG", path);
    }
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn coverage_lists_all_92_commands_with_exact_status() {
    let output = run_driver("coverage\n", None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 92);

    let mut covered = Vec::new();
    for line in &lines {
        let parts: Vec<&str> = line.splitn(4, ' ').collect();
        assert!(parts.len() >= 3, "short coverage row: {line}");
        match parts[2] {
            "partly" | "modelled" => covered.push(parts[0]),
            "outside" => {}
            other => panic!("unexpected coverage status {other:?} in {line:?}"),
        }
    }
    for name in [
        "display-message",
        "kill-window",
        "link-window",
        "list-panes",
        "list-sessions",
        "list-windows",
        "new-session",
        "new-window",
        "split-window",
    ] {
        assert!(covered.contains(&name), "{name} is not covered");
    }
    assert!(lines.contains(&"choose-buffer - outside interactive mode"));
    assert!(lines.contains(&"capture-pane capturep partly pane screen content"));
    assert!(lines.contains(&"clear-history clearhist modelled"));
    assert!(lines.contains(&"pipe-pane pipep partly host pipe lifecycle"));
    assert!(lines.contains(
        &"new-session new partly terminal attachment, client attachment, unavailable caller directory, unsupported formats"
    ));
}

#[test]
fn protocol_handles_setup_run_reset_spawn_failure_and_outside_requests() {
    let fail_reason = "fork failed: Resource temporarily unavailable";
    let script = [
        format!("reset {} none {}", hex(b"/bin/sh"), hex(b"TZ=UTC")),
        format!("caller - {} {}", hex(b"/tmp"), hex(b"/home/user")),
        format!("caller-env - {}", hex(b"TERM=xterm")),
        format!("file {} {}", hex(b"/tmp/a.conf"), hex(b"set -g mouse on\n")),
        "notes on".to_owned(),
        "notes off".to_owned(),
        run_cmd_line(&["new-session", "-d", "-s", "w", "cat", "-"]),
        format!("host-spawn-fails {}", hex(fail_reason.as_bytes())),
        run_cmd_line(&["new-window", "-d", "-t", "w:1", "cat", "-"]),
        run_cmd_line(&["attach-session", "-t", "w"]),
        format!(
            "text - {}",
            hex(b"display-message -p '#{session_name}'; list-sessions -F '#{session_id}'")
        ),
        "alert-activity 0".to_owned(),
        "alert-bell 0".to_owned(),
        "alert-tick 1".to_owned(),
        "disconnect 0".to_owned(),
        "event 61".to_owned(),
        format!("reset {} {}", hex(b"/bin/sh"), hex(b"vi")),
        run_cmd_line(&["new-session", "-d", "-s", "fresh", "cat", "-"]),
        run_cmd_line(&[
            "list-windows",
            "-t",
            "fresh",
            "-F",
            "#{session_id}:#{window_id}",
        ]),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let expected_err = format!("create window failed: {fail_reason}");
    let expected = [
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok",
        "ok 0",
        ".",
        "ok",
        &format!("error 0 {}", hex(expected_err.as_bytes())),
        ".",
        &format!("error 0 {}", hex(b"open terminal failed: not a terminal")),
        ".",
        "ok 2",
        &hex(b"w"),
        &hex(b"$0"),
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "bad",
        "ok 0",
        ".",
        "ok",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"$0:@0"),
        ".",
    ]
    .join("\n")
        + "\n";

    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn protocol_wires_clients_caller_disconnect_text_and_state() {
    let script = [
        format!("reset {} none", hex(b"/bin/sh")),
        run_cmd_line(&["new-session", "-d", "-s", "s0", "cat", "-"]),
        format!("client {} 0", hex(b"c0")),
        format!("client-bytes {} -", hex(b"c1")),
        format!("client {} 99", hex(b"missing")),
        format!("caller 0 {} {}", hex(b"/work"), hex(b"/home/c0")),
        format!("caller-env 0 {}", hex(b"FOO=bar")),
        format!(
            "text 0 {}",
            hex(b"display-message -p one; kill-window -t missing; display-message -p two")
        ),
        "disconnect 0".to_owned(),
        "disconnect 1".to_owned(),
        "state".to_owned(),
        "lock-activity 0 1".to_owned(),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[0], "ok");
    assert_eq!(lines[1], "ok 0");
    assert_eq!(lines[2], ".");
    assert_eq!(lines[3], "ok 0");
    assert_eq!(lines[4], "ok 1");
    assert_eq!(lines[5], "bad");
    assert_eq!(lines[6], "ok");
    assert_eq!(lines[7], "ok");
    assert_eq!(
        lines[8],
        format!("error 1 {}", hex(b"can't find window: missing"))
    );
    assert_eq!(lines[9], hex(b"one"));
    assert_eq!(lines[10], ".");
    assert_eq!(lines[11], "ok 0");
    assert_eq!(lines[12], ".");
    assert_eq!(lines[13], "bad");
    assert!(lines[14].starts_with("sessions=1 clients=1"));
    assert_eq!(lines[lines.len() - 2], ".");
    assert_eq!(lines[lines.len() - 1], "outside lock-activity is not built");
}

#[test]
fn matches_lean_token_trimming_decimal_parsing_and_caller_validation() {
    let script = [
        "notes\t \t on\r",
        "caller 0 - -",
        "caller-env 0 413d31",
        "run 0 6c6973742d73657373696f6e73",
        "text 0 61",
        "text -",
        "text - zz",
        "text - 61 62",
        "text -\t 61",
        "alert-activity +0",
        "alert-bell abc",
        "alert-tick -1",
        "alert-tick 1 2",
        "event zz",
        "disconnect -",
        "state extra",
        "client zz -",
        "unknown-verb 1 2",
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let no_sessions = format!("error 0 {}", hex(b"no sessions"));
    let expected = [
        "ok",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        no_sessions.as_str(),
        ".",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
        "bad",
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn rejects_overlong_request_line_with_bad_and_recovers() {
    let mut script = String::with_capacity(4 * 1024 * 1024 + 64);
    for _ in 0..(4 * 1024 * 1024 + 8) {
        script.push('a');
    }
    script.push('\n');
    script.push_str("notes on\n");

    let output = run_driver(&script, None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "bad\nok\n");
}

#[test]
fn logs_differences_jsonl_and_prints_real_answer() {
    let log_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("differences-log.jsonl");
    let _ = fs::remove_file(&log_path);

    let kill_line = run_cmd_line(&["kill-window", "-a", "-t", "$0:0"]);
    let script = [
        format!("reset {} none", hex(b"/bin/sh")),
        run_cmd_line(&["new-session", "-d", "-s", "s0", "-n", "w0", "cat", "-"]),
        run_cmd_line(&["link-window", "-d", "-s", "$0:0", "-t", "$0:1"]),
        kill_line.clone(),
        run_cmd_line(&[
            "list-windows",
            "-a",
            "-F",
            "#{session_name}:#{window_index}:#{window_id}",
        ]),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, Some(&log_path));
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let expected_stdout = [
        "ok",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"s0:0:@0"),
        ".",
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected_stdout);

    let logged = fs::read_to_string(&log_path).unwrap();
    let expected_json = format!(
        "{{\"cwd\":null,\"home\":null,\"request\":\"{kill_line}\",\"quirks\":[\"server.kill-window-a-double-link-destroys\"]}}\n"
    );
    assert_eq!(logged, expected_json);
}

#[test]
fn runs_real_shell_jobs_real_files_and_marks_background_jobs_outside() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("driver-real-host");
    let work = base.join("work");
    let home = base.join("home");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::write(work.join("g1.conf"), b"set-option -g @globbed one\n").unwrap();
    fs::write(work.join("g2.conf"), b"set-option -ga @globbed two\n").unwrap();

    let work_bytes = work.as_os_str().as_encoded_bytes();
    let home_bytes = home.as_os_str().as_encoded_bytes();
    let saved_path = work.join("saved.bin");
    let saved_str = saved_path.to_str().unwrap();

    let script = [
        format!("reset {} none", hex(b"/bin/sh")),
        format!("caller - {} {}", hex(work_bytes), hex(home_bytes)),
        format!(
            "caller-env - {} {}",
            hex(b"PATH=/usr/local/bin:/usr/bin:/bin"),
            hex(format!("HOME={}", home.display()).as_bytes()),
        ),
        run_cmd_line(&["new-session", "-d", "-s", "w", "cat", "-"]),
        run_cmd_line(&["set-environment", "-g", "MY_ENV", "from-tmux"]),
        run_cmd_line(&[
            "run-shell",
            "printf '%s|%s|%s|%s\\n' \"$0\" \"$PWD\" \"$HOME\" \"$MY_ENV\"; echo noisy >&2",
        ]),
        run_cmd_line(&["run-shell", "-E", "echo err-only >&2"]),
        run_cmd_line(&[
            "run-shell",
            "-c",
            "/nonexistent-driver-host-dir",
            "printf '%s\\n' \"$PWD\"",
        ]),
        run_cmd_line(&["run-shell", "exit 3"]),
        run_cmd_line(&[
            "if-shell",
            "true",
            "set-option -g @if_ok yes",
            "set-option -g @if_ok no",
        ]),
        run_cmd_line(&["show-options", "-gv", "@if_ok"]),
        run_cmd_line(&["set-buffer", "-b", "b0", "real-bytes"]),
        run_cmd_line(&["save-buffer", "-b", "b0", saved_str]),
        run_cmd_line(&["load-buffer", "-b", "b1", saved_str]),
        run_cmd_line(&["show-buffer", "-b", "b1"]),
        run_cmd_line(&["load-buffer", "/nonexistent-driver-host-file"]),
        run_cmd_line(&["source-file", "g*.conf"]),
        run_cmd_line(&["show-options", "-gv", "@globbed"]),
        run_cmd_line(&["run-shell", "-b", "-C", "set-option -g @bg_commands ready"]),
        run_cmd_line(&["show-options", "-gv", "@bg_commands"]),
        run_cmd_line(&["run-shell", "-b", "true"]),
        run_cmd_line(&["run-shell", "-b", "-E", "true"]),
        run_cmd_line(&[
            "run-shell",
            "-b",
            "-d",
            "1",
            "-C",
            "display-message -p delayed",
        ]),
        run_cmd_line(&["if-shell", "-b", "true", "display-message -p bg"]),
        run_cmd_line(&["if-shell", "-b", "-F", "1", "display-message -p sync-fmt"]),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let expected_shell_line = format!("sh|{}|{}|from-tmux", work.display(), home.display());
    let expected = [
        "ok",
        "ok",
        "ok",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(expected_shell_line.as_bytes()),
        ".",
        "ok 1",
        &hex(b"err-only"),
        ".",
        "ok 1",
        &hex(home_bytes),
        ".",
        "error 1 -",
        &hex(b"'exit 3' returned 3"),
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"yes"),
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"real-bytes"),
        "stdout-raw",
        ".",
        &format!(
            "error 0 {}",
            hex(b"No such file or directory: /nonexistent-driver-host-file")
        ),
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"onetwo"),
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"ready"),
        ".",
        "outside exit sweep and pending job order",
        "outside exit sweep and pending job order",
        "outside exit sweep and pending job order",
        "outside background if-shell job timing is nondeterministic",
        "ok 1",
        &hex(b"sync-fmt"),
        ".",
    ]
    .join("\n")
        + "\n";

    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    assert_eq!(fs::read(&saved_path).unwrap(), b"real-bytes");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn connected_client_step_that_leaves_a_session_for_the_unattached_sweep_is_outside() {
    let script = [
        format!("reset {} none", hex(b"/bin/sh")),
        run_cmd_line(&["new-session", "-d", "-s", "main", "cat", "-"]),
        run_cmd_line(&["new-session", "-d", "-s", "other", "cat", "-"]),
        run_cmd_line(&["new-session", "-d", "-s", "spare", "cat", "-"]),
        format!("client {} 0", hex(b"c0")),
        format!(
            "text 0 {}",
            hex(b"set-option -t other destroy-unattached on ; kill-session -t spare")
        ),
        run_cmd_line(&["list-sessions", "-F", "#{session_name}"]),
        run_cmd_line(&["list-sessions", "-F", "#{session_name}"]),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    let expected = [
        "ok",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 0",
        "outside destroy-unattached",
        "ok 2",
        &hex(b"main"),
        &hex(b"other"),
        ".",
        "ok 1",
        &hex(b"main"),
        ".",
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn step_that_leaves_a_rename_waiting_for_the_interval_is_outside() {
    let script = [
        format!("reset {} none", hex(b"/bin/sh")),
        run_cmd_line(&["new-session", "-d", "-s", "main", "-n", "log", "cat", "-"]),
        run_cmd_line(&[
            "set-option",
            "-w",
            "-t",
            "@0",
            "automatic-rename-format",
            "named-#{pane_id}",
            ";",
            "set-option",
            "-w",
            "-t",
            "@0",
            "automatic-rename",
            "on",
        ]),
        run_cmd_line(&["display-message", "-p", "-t", "@0", "#{window_name}"]),
        run_cmd_line(&["split-window", "-d", "-t", "@0", "cat", "-"]),
        run_cmd_line(&["split-window", "-t", "@0", "cat", "-"]),
    ]
    .join("\n")
        + "\n";

    let output = run_driver(&script, None);
    assert!(output.status.success());
    let expected = [
        "ok",
        "ok 0",
        ".",
        "ok 0",
        ".",
        "ok 1",
        &hex(b"named-%0"),
        ".",
        "ok 0",
        ".",
        "outside automatic rename needs the 500 ms timer",
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}
