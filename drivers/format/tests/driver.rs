use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[test]
fn driver_protocol_and_differences_log() {
    let log_path = std::env::temp_dir().join(format!(
        "multiplexer-format-diff-test-{}.jsonl",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&log_path);

    let mut child = Command::new(env!("CARGO_BIN_EXE_format-driver"))
        .env("MUX_DIFFERENCES_LOG", &log_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn format-driver");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));

    let mut send = |line: &str| -> String {
        writeln!(stdin, "{line}").expect("write");
        stdin.flush().expect("flush");
        let mut resp = String::new();
        reader.read_line(&mut resp).expect("read");
        resp.trim_end_matches(['\r', '\n']).to_string()
    };

    assert_eq!(send("reset"), "ok");
    assert_eq!(send("now 1704110400"), "ok");
    assert_eq!(send(&format!("zone 0 {}", hex(b"UTC"))), "ok");
    assert_eq!(send("scope 0"), "ok");
    assert_eq!(send("objects 0 1 1 1"), "ok");
    assert_eq!(
        send(&format!("var 0 {} {}", hex(b"@ts"), hex(b"1704110400"))),
        "ok"
    );
    assert_eq!(
        send(&format!("var 0 {} {}", hex(b"@df"), hex(b"%Y##,%m#"))),
        "ok"
    );
    assert_eq!(send("scope 1"), "ok");
    assert_eq!(send("objects 1 1 1 1"), "ok");
    assert_eq!(
        send(&format!("var 1 {} {}", hex(b"window_index"), hex(b"0"))),
        "ok"
    );
    assert_eq!(send("scope 2"), "ok");
    assert_eq!(send("objects 2 1 1 1"), "ok");
    assert_eq!(
        send(&format!("var 2 {} {}", hex(b"window_index"), hex(b"1"))),
        "ok"
    );
    assert_eq!(send("loop 0 windows 1*"), "ok");
    assert_eq!(send("loop 1 windows 1*"), "ok");
    assert_eq!(send("loop-sort 1 windows index 1 1*"), "ok");
    assert_eq!(
        send(&format!("expand 0 {}", hex(b"#{W:#I(#{Wr:#I})}"))),
        format!("ok {}", hex(b"0(0)"))
    );

    assert_eq!(send("loop 0 windows 1* 2"), "ok");
    assert_eq!(send("loop 1 windows 1* 2"), "ok");
    assert_eq!(send("loop-sort 1 windows index 1 2 1*"), "ok");
    assert_eq!(send("loop 2 windows 1* 2"), "ok");
    assert_eq!(send("loop-sort 2 windows index 1 2 1*"), "ok");

    assert_eq!(
        send(&format!("expand 0 {}", hex(b"#{@ts}"))),
        format!("ok {}", hex(b"1704110400"))
    );
    assert_eq!(
        send(&format!("expand 0 {}", hex(b"#(echo hi)"))),
        format!("outside {}", hex(b"job"))
    );
    assert_eq!(
        send(&format!("expand 0 {}", hex(b"#{t/f/#{@df}/:@ts}"))),
        format!("outside {}", hex(b"format.strip-drops-hashes-and-trailing"))
    );
    assert_eq!(
        send(&format!("expand 0 {}", hex(b"#{W:#I(#{Wr:#I})}"))),
        format!("outside {}", hex(b"format.reentrant-loop-static-array"))
    );
    assert_eq!(
        send("loop-rebase windows 0 1 2"),
        format!("outside {}", hex(b"loop-rebase"))
    );
    assert_eq!(send("loop-rebase windows 0 1 99"), "bad");

    drop(stdin);
    let status = child.wait().expect("wait");
    assert!(status.success());

    let log = std::fs::read_to_string(&log_path).expect("read diff log");
    let _ = std::fs::remove_file(&log_path);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("\"quirks\":[\"format.strip-drops-hashes-and-trailing\"]"));
    assert!(lines[1].contains("\"quirks\":[\"format.reentrant-loop-static-array\"]"));
}
