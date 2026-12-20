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

fn run_line(argv: &[&[u8]]) -> String {
    let mut parts = vec![String::from("run")];
    parts.extend(argv.iter().map(|arg| encode_hex(arg)));
    parts.join(" ")
}

#[test]
fn buffers_protocol_roundtrip_and_outside() {
    let log_path =
        env::temp_dir().join(format!("buffers-driver-diff-{}.jsonl", std::process::id()));
    let _ = fs::remove_file(&log_path);

    let long_name = vec![b'a'; 4_097];
    let set_long_name = run_line(&[b"set-buffer", b"-b", &long_name, b"x"]);
    let mut big_newlines = vec![b'\n'; 65_536];
    big_newlines.push(b'x');
    let sep = vec![b's'; 1_024];
    let paste_over = run_line(&[b"paste-buffer", b"-d", b"-b", b"big", b"-s", &sep]);

    let input = [
        String::from("reset"),
        String::from("limit 2"),
        String::from("pane 1 0 1"),
        format!("file {}", encode_hex(b"a\x00b\n")),
        run_line(&[b"load-buffer", b"/tmp/in.bin"]),
        run_line(&[b"show-buffer"]),
        run_line(&[b"save-buffer", b"-"]),
        run_line(&[b"paste-buffer", b"-p"]),
        run_line(&[b"list-buffers", b"-F", b"#{buffer_name}"]),
        set_long_name.clone(),
        format!("file {}", encode_hex(&big_newlines)),
        run_line(&[b"load-buffer", b"-b", b"big", b"/tmp/big.bin"]),
        paste_over.clone(),
        run_line(&[b"show-buffer", b"-b", b"big"]),
        String::from("limit 0"),
    ]
    .join("\n")
        + "\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_buffers-driver"))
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
        String::from("ok"),
        String::from("ok 0"),
        String::from("pane -"),
        String::from("ok 1"),
        encode_hex(b"a\x00b\n"),
        String::from("pane -"),
        String::from("ok 1"),
        encode_hex(b"a\x00b\n"),
        String::from("pane -"),
        String::from("ok 0"),
        format!("pane {}", encode_hex(b"\x1b[200~a^@b\r\x1b[201~")),
        String::from("outside"),
        String::from("outside"),
        String::from("ok"),
        String::from("ok 0"),
        String::from("pane -"),
        String::from("outside"),
        String::from("ok 1"),
        encode_hex(&big_newlines),
        String::from("pane -"),
        String::from("bad"),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    assert_eq!(
        logged,
        format!(
            "{{\"request\":\"{set_long_name}\",\"quirks\":[\"limit.buffers.name-bytes\"]}}\n\
             {{\"request\":\"{paste_over}\",\"quirks\":[\"limit.buffers.paste-output-bytes\"]}}\n"
        )
    );
}
