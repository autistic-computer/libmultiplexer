use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".to_owned();
    }
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[test]
fn parse_driver_speaks_protocol_and_logs_fixes() {
    let log_path =
        std::env::temp_dir().join(format!("parse-driver-test-{}.jsonl", std::process::id()));
    let _ = fs::remove_file(&log_path);

    let mut child = Command::new(env!("CARGO_BIN_EXE_parse-driver"))
        .env("MUX_DIFFERENCES_LOG", &log_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deep_blocks = format!(
        "{}list-sessions{}",
        "if-shell -F 1 { ".repeat(65),
        " }".repeat(65),
    );
    let script = format!(
        "reset\n\
         env {} {}\n\
         home {}\n\
         userhome {} {}\n\
         alias {}\n\
         string {}\n\
         hidden\n\
         argv {} {}\n\
         file {} {}\n\
         string {}\n\
         reset\n\
         string {}\n",
        hex(b"FOO"),
        hex(b"bar"),
        hex(b"/home/u"),
        hex(b"alice"),
        hex(b"/home/alice"),
        hex(b"hi=display-message"),
        hex(b"%hidden SEC=1\nhi $FOO"),
        hex(b"list-sessions"),
        hex(b";"),
        hex(b"-"),
        hex(b"list-sessions\n"),
        hex(b"display-message \"\\U00110000\""),
        hex(deep_blocks.as_bytes()),
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        vec![
            "ok",
            "ok",
            "ok",
            "ok",
            "ok",
            &format!("ok {}", hex(b"display-message bar")),
            &format!("ok {}", hex(b"SEC")),
            &format!("ok {}", hex(b"list-sessions")),
            &format!("ok {}", hex(b"-:1: list-sessions\n")),
            &format!("error {}", hex(b"invalid \\U argument")),
            "ok",
            &format!("error {}", hex(b"block nesting limit exceeded")),
        ]
    );

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    let expected_setup = format!(
        "[\"env {} {}\",\"home {}\",\"userhome {} {}\",\"alias {}\"]",
        hex(b"FOO"),
        hex(b"bar"),
        hex(b"/home/u"),
        hex(b"alice"),
        hex(b"/home/alice"),
        hex(b"hi=display-message"),
    );
    assert_eq!(
        logged,
        format!(
            "{{\"request\":\"string {}\",\"setup\":{},\"reply\":\"error {}\",\"hidden\":[\"{}\"],\"quirks\":[\"parse.unicode-above-max\"]}}\n\
             {{\"request\":\"string {}\",\"setup\":[],\"reply\":\"error {}\",\"hidden\":[],\"quirks\":[\"limit.parse.block-depth\"]}}\n",
            hex(b"display-message \"\\U00110000\""),
            expected_setup,
            hex(b"invalid \\U argument"),
            hex(b"SEC"),
            hex(deep_blocks.as_bytes()),
            hex(b"block nesting limit exceeded"),
        )
    );
}
