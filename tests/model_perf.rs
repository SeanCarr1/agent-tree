//! Perf checks, ignored by default: `cargo test --release --test model_perf -- --ignored --nocapture`
mod model_common;
use agent_tree::event::{Input, RawEvent};
use agent_tree::model::Model;
use model_common::*;
use serde_json::json;
use std::time::Instant;

/// Deterministic synthetic session: 1 main + 20 subagents, Pre/Post pairs of mixed tools.
fn synth(sid: &str, n_events: usize) -> Vec<Input> {
    let tools = ["Read", "Edit", "Grep", "Bash", "Write"];
    let mut v = Vec::with_capacity(n_events);
    let mut x: u64 = 0x9E3779B97F4A7C15;
    let mut ts = 0.0;
    for k in 0..n_events / 2 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let th = (x % 21) as usize;
        let tool = tools[(x >> 8) as usize % tools.len()];
        let input = match tool {
            "Bash" => json!({"command": format!("npm test -- shard {}", k % 50)}),
            "Grep" => json!({"pattern": "foo"}),
            _ => {
                json!({"file_path": format!("/work/repo/.claude/worktrees/w{th}/src/f{}.ts", k % 300)})
            }
        };
        let mk = |ev: &str, ts: f64| {
            let mut e: RawEvent = raw(ts, ev, sid);
            e.ts = T0 + ts;
            if th > 0 {
                e.aid = Some(format!("a{th}"));
                e.atype = Some("general-purpose".into());
                e.cwd = Some(format!("/work/repo/.claude/worktrees/w{th}"));
            } else {
                e.cwd = Some("/work/repo".into());
            }
            e.tool = Some(tool.into());
            e.tuid = Some(format!("tu{k}"));
            e.input = Some(input.clone());
            e
        };
        ts += 0.001;
        v.push(Input::Raw(mk("PreToolUse", ts)));
        ts += 0.001;
        let mut post = mk("PostToolUse", ts);
        post.ok = Some(true);
        post.resp = Some(json!({"stdout_tail": "41 passed, 2 failed"}));
        v.push(Input::Raw(post));
    }
    v
}

#[test]
#[ignore]
fn ingest_one_million_events() {
    let inputs = synth("big", 1_000_000);
    let mut m = Model::new();
    let t = Instant::now();
    for (i, inp) in inputs.iter().enumerate() {
        m.ingest(inp);
        if i % 10_000 == 0 {
            m.take_delta("big");
        }
    }
    let el = t.elapsed();
    let s = m.snapshot("big").unwrap();
    println!(
        "PERF ingest 1M events (500k slices, {} threads): {:?} ({:.0} ns/event)",
        s.threads.len(),
        el,
        el.as_nanos() as f64 / 1e6
    );
    assert_eq!(s.slices.len(), 500_000);
    assert!(el.as_secs_f64() < 30.0);
}

#[test]
#[ignore]
fn snapshot_of_50k_slices_serializes_fast() {
    let inputs = synth("s50", 100_000);
    let m = run(&inputs);
    let _warm = m.snapshot("s50").unwrap();
    drop(_warm);
    let t = Instant::now();
    let snap = m.snapshot("s50").unwrap();
    let t_snap = t.elapsed();
    let t = Instant::now();
    let json = serde_json::to_vec(&snap).unwrap();
    let t_ser = t.elapsed();
    println!(
        "PERF 50k-slice snapshot: build {:?}, serialize {:?} ({} bytes)",
        t_snap,
        t_ser,
        json.len()
    );
    assert_eq!(snap.slices.len(), 50_000);
    assert!(t_ser < std::time::Duration::from_millis(100));
}
