//! Per-invocation timing of the built binary. Run in release for the SPEC target (<3 ms):
//! `cargo test --release --test hook_timing -- --nocapture`
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

#[test]
fn hook_invocation_time() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("events.jsonl");
    let payload = br#"{"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash","tool_use_id":"t","tool_input":{"command":"ls"},"tool_response":{"stdout":"x","exit_code":0}}"#;
    let mut times = Vec::new();
    for _ in 0..200 {
        let t = Instant::now();
        let mut c = Command::new(env!("CARGO_BIN_EXE_agent-tree"))
            .args(["hook", "--log"])
            .arg(&log)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(payload).unwrap();
        assert!(c.wait().unwrap().success());
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "hook spawn+run: median {:.2} ms, p95 {:.2} ms",
        times[100], times[190]
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 200);
    assert!(times[100] < 50.0, "median {} ms", times[100]);
}
