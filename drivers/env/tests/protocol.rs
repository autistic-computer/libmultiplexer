use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
};

fn encode_hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::from("-");
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

fn run_line(session: &str, argv: &[&[u8]]) -> String {
    let mut parts = vec![String::from("run"), String::from(session)];
    parts.extend(argv.iter().map(|arg| encode_hex(arg)));
    parts.join(" ")
}

#[test]
fn env_protocol_and_difference_log() {
    let log_path = env::temp_dir().join(format!("env-driver-diff-{}.jsonl", std::process::id()));
    let _ = fs::remove_file(&log_path);

    let long_name = vec![b'A'; 4_097];
    let set_at_unset_val = run_line("-", &[b"set-environment", b"-gu", b"-t", b"@", b"X", b"1"]);
    let set_long_name = run_line("-", &[b"set-environment", b"-g", &long_name, b"1"]);

    let input = [
        String::from("reset"),
        format!("global {} {}", encode_hex(b"SEED"), encode_hex(b"1")),
        String::from("session 0"),
        run_line("-", &[b"show-environment", b"-g", b"SEED"]),
        set_at_unset_val,
        run_line("-", &[b"set-environment", b"-g", b"-t", b"@", b"X", b"1"]),
        run_line("-", &[b"show-environment", b"-g", b"X"]),
        set_long_name.clone(),
        format!("run - {}", encode_hex(b"a\x00b")),
        String::from("bogus"),
    ]
    .join("\n")
        + "\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_env-driver"))
        .env("MUX_DIFFERENCES_LOG", &log_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let expected = [
        String::from("ok"),
        String::from("ok"),
        String::from("ok"),
        String::from("ok 1"),
        encode_hex(b"SEED=1"),
        format!("error 0 {}", encode_hex(b"no current client")),
        String::from("outside"),
        format!("error 0 {}", encode_hex(b"unknown variable: X")),
        String::from("outside"),
        String::from("bad"),
        String::from("bad"),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    let expected_req = run_line("-", &[b"set-environment", b"-g", b"-t", b"@", b"X", b"1"]);
    assert_eq!(
        logged,
        format!(
            "{{\"request\":\"{expected_req}\",\"quirks\":[\"env.setenv-g-at-writes-and-fails\"]}}\n\
             {{\"request\":\"{set_long_name}\",\"quirks\":[\"limit.env.name-bytes\"]}}\n"
        )
    );
}
