use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn driver_reports_outside_and_logs_quirk_id() {
    let mut log_path = env::temp_dir();
    log_path.push(format!(
        "multiplexer-driver-layout-test-{}.jsonl",
        std::process::id()
    ));
    let _ = fs::remove_file(&log_path);

    let mut child = Command::new(env!("CARGO_BIN_EXE_layout-driver"))
        .env("MUX_DIFFERENCES_LOG", &log_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    let script = concat!(
        "init 1 5\n",
        "split 0 v a c1\n",
        "split 0 v a c1\n",
        "preset tiled\n",
    );
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("ok tiled "));
    assert!(lines[1].starts_with("ok tiled "));
    assert!(lines[2].starts_with("ok tiled "));
    assert!(lines[3].starts_with("outside tiled "));

    let logged = fs::read_to_string(&log_path).unwrap();
    let _ = fs::remove_file(&log_path);
    assert_eq!(
        logged,
        "{\"request\":\"preset tiled\",\"quirks\":[\"layout.tiled-narrow-rows\"]}\n"
    );
}

fn run_driver(script: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_layout-driver"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(script).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn driver_bounds_load_and_handles_out_of_range_target_and_bad_focus() {
    let huge_count = format!("load 1 - - n h 10 10 {}\n", usize::MAX);
    let out_huge = run_driver(huge_count.as_bytes());
    assert!(!out_huge.status.success());
    let err_huge = String::from_utf8_lossy(&out_huge.stderr);
    assert!(err_huge.contains("bad load"), "stderr was: {err_huge}");
    assert!(!err_huge.contains("panicked"), "stderr was: {err_huge}");

    let mut deep = String::from("load 1 - - ");
    for _ in 0..300 {
        deep.push_str("n h 10 10 1 ");
    }
    deep.push_str("p 0 10 10\n");
    let out_deep = run_driver(deep.as_bytes());
    assert!(!out_deep.status.success());
    let err_deep = String::from_utf8_lossy(&out_deep.stderr);
    assert!(err_deep.contains("bad load"), "stderr was: {err_deep}");

    let target_script = concat!(
        "load 4294967296 - - p 4294967295 80 24\n",
        "select 4294967296\n",
        "select 4294967295\n",
    );
    let out_target = run_driver(target_script.as_bytes());
    assert!(out_target.status.success());
    let target_stdout = String::from_utf8(out_target.stdout).unwrap();
    let target_lines: Vec<&str> = target_stdout.lines().collect();
    assert_eq!(target_lines.len(), 3);
    assert!(target_lines[0].starts_with("ok tiled "));
    assert!(target_lines[0].ends_with(" 0:4294967295:0:0:80:24"));
    assert!(target_lines[1].starts_with("noop tiled "));
    assert!(target_lines[1].ends_with(" 0:4294967295:0:0:80:24"));
    assert!(target_lines[2].starts_with("ok tiled "));

    let bad_focus = run_driver(b"init 80 24\nfocus 999\n");
    assert!(!bad_focus.status.success());
    let err_focus = String::from_utf8_lossy(&bad_focus.stderr);
    assert!(err_focus.contains("bad focus"), "stderr was: {err_focus}");

    let refit_on_refusal = run_driver(b"load 1 3 1 p 0 5 1\nsplit 99 h a -\n");
    assert!(refit_on_refusal.status.success());
    let refit_stdout = String::from_utf8(refit_on_refusal.stdout).unwrap();
    let refit_lines: Vec<&str> = refit_stdout.lines().collect();
    assert_eq!(refit_lines.len(), 2);
    assert!(refit_lines[0].ends_with(" 0:0:0:0:5:1"));
    assert!(refit_lines[1].starts_with("noop tiled "));
    assert!(refit_lines[1].ends_with(" 0:0:0:0:3:1"));
}

#[test]
fn driver_floating_z_protocol_matches_lean_and_scene_mode_runs() {
    let proto_script = concat!(
        "init 80 24\n",
        "select-layout {\"V\":2,\"L\":{\"t\":\"p\",\"w\":10,\"h\":5,\"x\":2,\"y\":2,\"i\":0,\"z\":-1}}\n",
        "select-layout {\"V\":2,\"L\":{\"t\":\"h\",\"w\":80,\"h\":24,\"x\":0,\"y\":0,\"c\":[{\"t\":\"p\",\"w\":80,\"h\":24,\"x\":0,\"y\":0,\"i\":0,\"z\":0},{\"t\":\"p\",\"w\":10,\"h\":5,\"x\":2,\"y\":2,\"i\":1,\"z\":0}]}}\n",
        "select-layout {\"V\":2,\"L\":{\"t\":\"p\",\"w\":10,\"h\":5,\"x\":2,\"y\":2,\"i\":0,\"z\":0}}\n",
    );
    let out = run_driver(proto_script.as_bytes());
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4);
    assert!(lines[1].starts_with("noop tiled "));
    assert!(lines[1].contains("\tinvalid floating zindex -1: "));
    assert!(lines[2].starts_with("noop tiled "));
    assert!(lines[2].contains("\tduplicate pane z-index: "));
    assert!(lines[3].starts_with("outside tiled "));

    let scene_script = concat!(
        "scene-init 80 24\n",
        "scene-new-pane active c20 c8 c5 c3 bordered regular hide attach unzoom\n",
        "scene-state\n",
    );
    let scene_out = run_driver(scene_script.as_bytes());
    assert!(scene_out.status.success());
    let scene_stdout = String::from_utf8(scene_out.stdout).unwrap();
    let scene_lines: Vec<&str> = scene_stdout.lines().collect();
    assert_eq!(scene_lines.len(), 3);
    assert_eq!(scene_lines[0], "ok");
    assert_eq!(scene_lines[1], "ok");
    assert!(scene_lines[2].contains("\"pane_id\":\"%1\""));
    assert!(scene_lines[2].contains("\"pane_floating_flag\":1"));
    assert!(
        scene_lines[2]
            .contains("\"pane_left\":6,\"pane_top\":4,\"pane_width\":18,\"pane_height\":6")
    );
}
