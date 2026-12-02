use agent_tree::server::{ServeOpts, serve_with};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

fn get(addr: std::net::SocketAddr, path: &str, read_for: Duration) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    let end = Instant::now() + read_for;
    let mut b = [0u8; 8192];
    while Instant::now() < end {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&b[..n]),
            Err(_) => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn line(ts: f64, ev: &str, extra: &str) -> String {
    format!("{{\"ts\":{ts},\"ev\":\"{ev}\",\"sid\":\"s1\",\"cwd\":\"/tmp/nogit\"{extra}}}\n")
}

#[test]
fn tails_log_and_streams() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("events.jsonl");
    let now = agent_tree::event::now_secs();
    std::fs::write(
        &log,
        line(now, "UserPromptSubmit", ",\"extra\":{\"prompt\":\"hi\"}"),
    )
    .unwrap();
    let opts = ServeOpts {
        port: 0,
        log_path: log.clone(),
        viewer_dir: None,
        demo: None,
        speed: 1.0,
        replay: None,
        open: false,
    };
    let (rtx, rrx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(serve_with(opts, Some(rtx)))
            .unwrap();
    });
    let addr = rrx.blocking_recv().unwrap();
    assert!(get(addr, "/api/health", Duration::from_secs(1)).ends_with("ok"));
    let idx = get(addr, "/", Duration::from_secs(1));
    assert!(idx.contains("text/html") && idx.contains("<canvas"));
    assert!(get(addr, "/app.js", Duration::from_secs(1)).contains("text/javascript"));
    assert!(get(addr, "/nope", Duration::from_secs(1)).starts_with("HTTP/1.1 404"));

    std::thread::sleep(Duration::from_millis(500));
    let ss = get(addr, "/api/sessions", Duration::from_secs(1));
    assert!(ss.contains("\"id\":\"s1\""), "{ss}");
    assert!(
        get(addr, "/api/sessions/zzz/snapshot", Duration::from_secs(1)).starts_with("HTTP/1.1 404")
    );

    // Stream, then append (partial line first) and expect a delta.
    let h =
        std::thread::spawn(move || get(addr, "/api/sessions/s1/stream", Duration::from_secs(3)));
    std::thread::sleep(Duration::from_millis(500));
    let l = line(
        now + 1.0,
        "PreToolUse",
        ",\"tool\":\"Read\",\"tuid\":\"t1\",\"input\":{\"file_path\":\"/tmp/a\"}",
    );
    let (a, b) = l.split_at(20);
    let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    f.write_all(a.as_bytes()).unwrap();
    f.flush().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    f.write_all(b.as_bytes()).unwrap();
    f.flush().unwrap();
    let body = h.join().unwrap();
    let i = body.find("event: snapshot").expect(&body);
    assert!(body[i..].contains("event: delta"), "{body}");
    assert!(body.contains("\"Read\"") || body.contains("Read"));
}
