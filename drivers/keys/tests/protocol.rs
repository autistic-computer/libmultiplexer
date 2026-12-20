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
fn keys_protocol_roundtrip_and_difference_log() {
    let log_path = env::temp_dir().join(format!("keys-driver-test-{}.jsonl", std::process::id()));
    let _ = fs::remove_file(&log_path);

    let fix_ctrl_nul = run_line(&[b"send-keys", b"C-[NUL]"]);
    let fix_meta_ctrl = run_line(&[b"send-keys", b"M-C-#"]);
    let input = [
        String::from("reset"),
        run_line(&[
            b"bind-key",
            b"-T",
            b"t1",
            b"-N",
            b"say hi",
            b"x",
            b"display-message",
            b"hi",
        ]),
        run_line(&[b"list-keys", b"-T", b"t1"]),
        run_line(&[b"list-keys", b"-N", b"-P", b"", b"-T", b"t1"]),
        run_line(&[b"send-keys", b"-N", b"2", b"Up"]),
        run_line(&[b"send-prefix"]),
        run_line(&[b"unbind-key", b"-q", b"-T", b"missing", b"x"]),
        fix_ctrl_nul.clone(),
        fix_meta_ctrl.clone(),
        String::from("bogus"),
    ]
    .join("\n")
        + "\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_keys-driver"))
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
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 1"),
        encode_hex(b"bind-key  -T t1 x display-message hi"),
        String::from("ok 1"),
        encode_hex(b" x say hi"),
        String::from("ok 0"),
        format!("keys {} {}", encode_hex(b"\x1b[A"), encode_hex(b"\x1b[A")),
        String::from("ok 0"),
        format!("keys {}", encode_hex(b"\x02")),
        String::from("error 0 -"),
        String::from("outside"),
        String::from("outside"),
        String::from("bad"),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    let expected_log = format!(
        "{{\"request\":\"{fix_ctrl_nul}\",\"quirks\":[\"keys.ctrl-nul-strchr\"]}}\n{{\"request\":\"{fix_meta_ctrl}\",\"quirks\":[\"keys.meta-ctrl-reject-partial\"]}}\n"
    );
    assert_eq!(logged, expected_log);
}

#[test]
fn bind_parses_blocks_env_aliases_and_list_conditionals() {
    let input = [
        String::from("reset"),
        run_line(&[
            b"bind-key",
            b"-r",
            b"-T",
            b"t1",
            b"a",
            b"if-shell -F 1 { display-message a ; display-message b } { list-buffers }",
        ]),
        run_line(&[
            b"bind-key",
            b"-T",
            b"t1",
            b"b",
            b"FOO=bar ; display-message $FOO",
        ]),
        run_line(&[b"bind-key", b"-T", b"t1", b"c", b"display-message $FOO"]),
        run_line(&[b"bind-key", b"-T", b"t1", b"d", b"splitp", b"-h"]),
        run_line(&[b"list-keys", b"-T", b"t1"]),
        run_line(&[b"list-keys", b"-T", b"t1", b"-F", b"#{?key_repeat,r,n}"]),
        String::from("reset"),
        run_line(&[b"bind-key", b"-T", b"t1", b"c", b"display-message $FOO"]),
        run_line(&[b"list-keys", b"-T", b"t1"]),
    ]
    .join("\n")
        + "\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_keys-driver"))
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
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 4"),
        encode_hex(
            b"bind-key -r -T t1 a if-shell -F 1 { display-message a ; display-message b } { list-buffers }",
        ),
        encode_hex(b"bind-key    -T t1 b display-message bar"),
        encode_hex(b"bind-key    -T t1 c display-message bar"),
        encode_hex(b"bind-key    -T t1 d split-window -h"),
        String::from("ok 4"),
        encode_hex(b"r"),
        encode_hex(b"n"),
        encode_hex(b"n"),
        encode_hex(b"n"),
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 1"),
        encode_hex(b"bind-key  -T t1 c display-message ''"),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn driver_handles_unicode_user1000_constant_and_logs_limit_ids() {
    let log_path = env::temp_dir().join(format!(
        "keys-driver-limits-test-{}.jsonl",
        std::process::id()
    ));
    let _ = fs::remove_file(&log_path);

    let long_table = vec![b'a'; 1_025];
    let long_prefix = vec![b'p'; 4_097];
    let over_table_req = run_line(&[b"bind-key", b"-T", &long_table, b"x", b"display-message"]);
    let over_prefix_req = run_line(&[b"list-keys", b"-N", b"-P", &long_prefix]);
    let input = [
        String::from("reset"),
        run_line(&[b"bind-key", b"-T", b"t1", b"0x41", b"display-message"]),
        run_line(&[b"bind-key", b"-T", b"t1", "é".as_bytes(), b"list-buffers"]),
        run_line(&[b"list-keys", b"-T", b"t1"]),
        run_line(&[b"send-keys", "é".as_bytes(), "M-é".as_bytes()]),
        run_line(&[b"bind-key", b"-T", b"t2", b"User1000", b"display-message"]),
        run_line(&[b"list-keys", b"-T", b"t2", b"-F", b"constant"]),
        over_table_req.clone(),
        over_prefix_req.clone(),
    ]
    .join("\n")
        + "\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_keys-driver"))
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
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 0"),
        String::from("ok 2"),
        encode_hex(b"bind-key  -T t1 A display-message"),
        encode_hex("bind-key  -T t1 é list-buffers".as_bytes()),
        String::from("ok 0"),
        format!(
            "keys {} {}",
            encode_hex(&[0xc3, 0xa9, 0x1b, 0xc3]),
            encode_hex(&[0xa9])
        ),
        String::from("ok 0"),
        String::from("ok 1"),
        encode_hex(b"constant"),
        String::from("outside"),
        String::from("outside"),
    ]
    .join("\n")
        + "\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    let expected_log = format!(
        "{{\"request\":\"{over_table_req}\",\"quirks\":[\"limit.keys.table-name-bytes\"]}}\n\
         {{\"request\":\"{over_prefix_req}\",\"quirks\":[\"limit.keys.prefix-bytes\"]}}\n"
    );
    assert_eq!(logged, expected_log);
}
