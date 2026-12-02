//! `agent-tree serve`. Ticket T5. See docs/SPEC.md §6.
//!
//! One actor task owns the `Model`. Everything else (log tailer, pacer, git poller, HTTP handlers)
//! talks to it through an mpsc channel, so the model needs no locks.
use crate::event::{GitObservation, Input, RawEvent, now_secs};
use crate::git::{GitWatcher, find_repo_root};
use crate::model::{Clock, Model};
use crate::protocol::{SessionInfo, Snapshot};
use crate::sim::{self, SimConfig};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

#[derive(Clone, Debug)]
pub struct ServeOpts {
    pub port: u16,
    pub log_path: PathBuf,
    /// Serve viewer files from disk instead of the embedded copy (dev).
    pub viewer_dir: Option<PathBuf>,
    /// Feed a simulated session instead of (in addition to) the log.
    pub demo: Option<SimConfig>,
    /// Sim/replay time multiplier.
    pub speed: f64,
    /// Replay this events.jsonl from the start, paced by `speed`, instead of tailing.
    pub replay: Option<PathBuf>,
    pub open: bool,
}

/// Every file listed in viewer/FILES.txt.
const FILES: &[(&str, &str, &str)] = &[
    (
        "index.html",
        "text/html; charset=utf-8",
        include_str!("../viewer/index.html"),
    ),
    (
        "app.js",
        "text/javascript; charset=utf-8",
        include_str!("../viewer/app.js"),
    ),
    (
        "panels.js",
        "text/javascript; charset=utf-8",
        include_str!("../viewer/panels.js"),
    ),
    (
        "style.css",
        "text/css; charset=utf-8",
        include_str!("../viewer/style.css"),
    ),
    (
        "dev/fake.js",
        "text/javascript; charset=utf-8",
        include_str!("../viewer/dev/fake.js"),
    ),
];

type DeltaTx = broadcast::Sender<Arc<str>>;

#[allow(clippy::large_enum_variant)]
enum Msg {
    Input(Input),
    Sessions(oneshot::Sender<Vec<SessionInfo>>),
    Snapshot(String, oneshot::Sender<Option<Snapshot>>),
    Subscribe(
        String,
        oneshot::Sender<Option<(Snapshot, broadcast::Receiver<Arc<str>>)>>,
    ),
    /// cwds of live sessions, for the git poller.
    LiveCwds(oneshot::Sender<Vec<String>>),
}

#[derive(Clone)]
struct App {
    tx: mpsc::Sender<Msg>,
    viewer_dir: Option<PathBuf>,
}

fn broadcast_delta(model: &mut Model, sid: &str, tx: &DeltaTx) {
    if let Some(d) = model.take_delta(sid)
        && let Ok(s) = serde_json::to_string(&d)
    {
        let _ = tx.send(Arc::from(s));
    }
}

async fn actor(mut rx: mpsc::Receiver<Msg>, paced: Option<f64>) {
    let start_wall = now_secs();
    let start = tokio::time::Instant::now();
    let mut model = Model::new();
    let mut subs: HashMap<String, DeltaTx> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        // Liveness runs on the wall clock; in demo/replay on the paced clock.
        let (now, is_paced) = match paced {
            Some(sp) => (start_wall + start.elapsed().as_secs_f64() * sp, true),
            None => (now_secs(), false),
        };
        model.set_clock(Some(Clock {
            now,
            paced: is_paced,
        }));
        tokio::select! {
            _ = tick.tick() => {
                subs.retain(|_, tx| tx.receiver_count() > 0);
                for (sid, tx) in &subs {
                    broadcast_delta(&mut model, sid, tx);
                }
            }
            m = rx.recv() => {
                let Some(m) = m else { return };
                match m {
                    Msg::Input(i) => model.ingest(&i),
                    Msg::Sessions(r) => { let _ = r.send(model.sessions()); }
                    Msg::Snapshot(sid, r) => { let _ = r.send(model.snapshot(&sid)); }
                    Msg::Subscribe(sid, r) => {
                        // Flush pending changes to existing subscribers first; with none, discard
                        // them (the snapshot already contains them).
                        if let Some(tx) = subs.get(&sid) {
                            broadcast_delta(&mut model, &sid, tx);
                        } else {
                            let _ = model.take_delta(&sid);
                        }
                        let out = model.snapshot(&sid).map(|snap| {
                            let tx = subs.entry(sid).or_insert_with(|| broadcast::channel(256).0);
                            (snap, tx.subscribe())
                        });
                        let _ = r.send(out);
                    }
                    Msg::LiveCwds(r) => {
                        let v = model.sessions().into_iter()
                            .filter(|s| s.live)
                            .filter_map(|s| s.cwd)
                            .collect();
                        let _ = r.send(v);
                    }
                }
            }
        }
    }
}

// ---------- sources ----------

fn parse_line(line: &str) -> Option<Input> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if let Ok(i) = serde_json::from_str::<Input>(line) {
        return Some(i);
    }
    serde_json::from_str::<RawEvent>(line).ok().map(Input::Raw)
}

#[cfg(unix)]
fn inode(m: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(m)
}
#[cfg(not(unix))]
fn inode(_: &std::fs::Metadata) -> u64 {
    0
}

/// Poll `path` every 100 ms from the beginning, handling partial lines and rotation.
async fn tail_log(path: PathBuf, tx: mpsc::Sender<Msg>) {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut offset = 0u64;
    let mut ino = None;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let Ok(meta) = tokio::fs::metadata(&path).await else {
            continue;
        };
        let id = inode(&meta);
        if (ino.is_some() && ino != Some(id)) || meta.len() < offset {
            offset = 0;
            buf.clear();
        }
        ino = Some(id);
        if meta.len() == offset {
            continue;
        }
        let Ok(mut f) = tokio::fs::File::open(&path).await else {
            continue;
        };
        if f.seek(std::io::SeekFrom::Start(offset)).await.is_err() {
            continue;
        }
        let mut chunk = Vec::new();
        if f.read_to_end(&mut chunk).await.is_err() {
            continue;
        }
        offset += chunk.len() as u64;
        buf.extend_from_slice(&chunk);
        while let Some(p) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=p).collect();
            if let Some(i) = parse_line(&String::from_utf8_lossy(&line))
                && tx.send(Msg::Input(i)).await.is_err()
            {
                return;
            }
        }
    }
}

fn shift(i: &mut Input, d: f64) {
    match i {
        Input::Raw(e) => e.ts += d,
        Input::Git(g) => {
            g.ts += d;
            for m in &mut g.merged {
                m.ts += d;
            }
        }
    }
}

/// Feed `inputs` on a paced clock: input `ts - base <= elapsed * speed` is ingested, with all
/// timestamps shifted by `start_wall - base` so the first event lands at "now".
async fn pace(mut inputs: Vec<Input>, speed: f64, tx: mpsc::Sender<Msg>) {
    inputs.sort_by(|a, b| a.ts().total_cmp(&b.ts()));
    let Some(base) = inputs.first().map(|i| i.ts()) else {
        return;
    };
    let d = now_secs() - base;
    let start = tokio::time::Instant::now();
    let speed = if speed > 0.0 { speed } else { 1.0 };
    let mut it = inputs.into_iter().peekable();
    while it.peek().is_some() {
        let limit = base + start.elapsed().as_secs_f64() * speed;
        while let Some(mut i) = it.next_if(|i| i.ts() <= limit) {
            shift(&mut i, d);
            if tx.send(Msg::Input(i)).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One GitWatcher per repo root of a live session, polled every 2 s.
async fn git_poller(tx: mpsc::Sender<Msg>) {
    let mut watchers: HashMap<PathBuf, Option<GitWatcher>> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (r, rx) = oneshot::channel();
        if tx.send(Msg::LiveCwds(r)).await.is_err() {
            return;
        }
        let Ok(cwds) = rx.await else { return };
        let mut roots: HashSet<PathBuf> = HashSet::new();
        for c in cwds {
            let c = PathBuf::from(c);
            if c.is_dir()
                && let Some(root) = tokio::task::spawn_blocking(move || find_repo_root(&c))
                    .await
                    .ok()
                    .flatten()
            {
                roots.insert(root);
            }
        }
        watchers.retain(|k, _| roots.contains(k));
        for root in roots {
            let mut w = watchers
                .remove(&root)
                .flatten()
                .unwrap_or_else(|| GitWatcher::new(&root));
            let res = tokio::task::spawn_blocking(move || {
                let o: anyhow::Result<Option<GitObservation>> = w.poll(now_secs());
                (w, o)
            })
            .await;
            let Ok((w, o)) = res else { continue };
            watchers.insert(root, Some(w));
            if let Ok(Some(o)) = o
                && tx.send(Msg::Input(Input::Git(o))).await.is_err()
            {
                return;
            }
        }
    }
}

// ---------- http ----------

async fn static_file(State(app): State<App>, uri: axum::http::Uri) -> Response {
    let p = uri.path().trim_start_matches('/');
    let p = if p.is_empty() { "index.html" } else { p };
    let Some((name, ct, embedded)) = FILES.iter().find(|f| f.0 == p) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body = match &app.viewer_dir {
        Some(d) => tokio::fs::read_to_string(d.join(name))
            .await
            .unwrap_or_else(|_| embedded.to_string()),
        None => embedded.to_string(),
    };
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(ct)),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        body,
    )
        .into_response()
}

async fn ask<T>(app: &App, f: impl FnOnce(oneshot::Sender<T>) -> Msg) -> Option<T> {
    let (r, rx) = oneshot::channel();
    app.tx.send(f(r)).await.ok()?;
    rx.await.ok()
}

async fn api_sessions(State(app): State<App>) -> Response {
    match ask(&app, Msg::Sessions).await {
        Some(v) => axum::Json(v).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn api_snapshot(State(app): State<App>, Path(id): Path<String>) -> Response {
    match ask(&app, |r| Msg::Snapshot(id, r)).await.flatten() {
        Some(s) => axum::Json(s).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn api_stream(State(app): State<App>, Path(id): Path<String>) -> Response {
    let Some((snap, rx)) = ask(&app, |r| Msg::Subscribe(id, r)).await.flatten() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let first = Event::default()
        .event("snapshot")
        .data(serde_json::to_string(&snap).unwrap_or_default());
    // A lagged receiver ends the stream; the client reconnects and gets a fresh snapshot.
    let deltas = BroadcastStream::new(rx)
        .map_while(|r| r.ok())
        .map(|s| Event::default().event("delta").data(&*s));
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        Box::pin(tokio_stream::once(first).chain(deltas).map(Ok));
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

fn router(tx: mpsc::Sender<Msg>, viewer_dir: Option<PathBuf>) -> Router {
    Router::new()
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/sessions", get(api_sessions))
        .route("/api/sessions/{id}/snapshot", get(api_snapshot))
        .route("/api/sessions/{id}/stream", get(api_stream))
        .fallback(static_file)
        .with_state(App { tx, viewer_dir })
}

fn open_browser(url: &str) {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(windows) {
        ("cmd", vec!["/C", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

pub async fn serve(opts: ServeOpts) -> anyhow::Result<()> {
    serve_with(opts, None).await
}

/// Like `serve`, reporting the bound address through `ready` (tests use port 0).
pub async fn serve_with(
    opts: ServeOpts,
    ready: Option<oneshot::Sender<SocketAddr>>,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", opts.port)).await?;
    let addr = listener.local_addr()?;
    let (tx, rx) = mpsc::channel(4096);
    let paced = (opts.replay.is_some() || opts.demo.is_some()).then_some(if opts.speed > 0.0 {
        opts.speed
    } else {
        1.0
    });
    tokio::spawn(actor(rx, paced));

    if let Some(file) = &opts.replay {
        let text = std::fs::read_to_string(file)?;
        let inputs: Vec<Input> = text.lines().filter_map(parse_line).collect();
        tokio::spawn(pace(inputs, opts.speed, tx.clone()));
    } else if let Some(cfg) = &opts.demo {
        let inputs = sim::generate(cfg, now_secs());
        tokio::spawn(pace(inputs, opts.speed, tx.clone()));
    } else {
        tokio::spawn(tail_log(opts.log_path.clone(), tx.clone()));
        tokio::spawn(git_poller(tx.clone()));
    }

    let url = format!("http://{addr}/");
    println!("agent-tree listening on {url}");
    if opts.open {
        open_browser(&url);
    }
    if let Some(r) = ready {
        let _ = r.send(addr);
    }
    axum::serve(listener, router(tx, opts.viewer_dir.clone()))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
