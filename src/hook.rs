//! `agent-tree hook`. Ticket T1. See docs/SPEC.md §2.
use crate::event::{RawEvent, now_secs};
use serde_json::{Map, Value, json};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::Path;

/// Rotate the log when it is larger than this before a write.
const ROTATE_BYTES: u64 = 200 * 1024 * 1024;
/// Maximum serialized line size.
const MAX_LINE: usize = 8 * 1024;

const INPUT_KEYS: &[&str] = &[
    "file_path",
    "path",
    "notebook_path",
    "pattern",
    "glob",
    "url",
    "query",
    "description",
    "subagent_type",
    "isolation",
    "run_in_background",
];

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// First `n` chars.
fn head(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

/// Last `n` chars.
fn tail(t: &str, n: usize) -> String {
    let len = t.chars().count();
    t.chars().skip(len.saturating_sub(n)).collect()
}

fn compact_input(inp: &Value) -> Option<Value> {
    let o = inp.as_object()?;
    let mut m = Map::new();
    for k in INPUT_KEYS {
        if let Some(v) = o.get(*k) {
            m.insert((*k).to_string(), v.clone());
        }
    }
    if let Some(c) = o.get("command").and_then(Value::as_str) {
        m.insert("command".into(), Value::String(head(c, 300)));
    }
    (!m.is_empty()).then_some(Value::Object(m))
}

fn bash_exit(r: &Value) -> Option<i64> {
    r.get("exit_code")
        .or_else(|| r.get("exitCode"))
        .and_then(Value::as_i64)
}

/// Returns (compacted resp, ok-from-response).
fn compact_resp(tool: &str, r: &Value) -> (Option<Value>, bool) {
    if let Some(t) = r.as_str() {
        return (Some(json!({ "error": head(t, 300) })), false);
    }
    let Some(o) = r.as_object() else {
        return (None, true);
    };
    let mut ok = o.get("is_error").and_then(Value::as_bool) != Some(true);
    let mut m = Map::new();
    let copy = |m: &mut Map<String, Value>, keys: &[&str]| {
        for k in keys {
            if let Some(v) = o.get(*k) {
                m.insert((*k).to_string(), v.clone());
            }
        }
    };
    match tool {
        "Agent" | "Task" => copy(&mut m, &["agentId", "status", "totalTokens"]),
        "Bash" => {
            if let Some(c) = bash_exit(r) {
                m.insert("exit_code".into(), json!(c));
                if c != 0 {
                    ok = false;
                }
            }
            copy(&mut m, &["interrupted"]);
            for (k, out) in [("stdout", "stdout_tail"), ("stderr", "stderr_tail")] {
                if let Some(t) = o.get(k).and_then(Value::as_str) {
                    m.insert(out.into(), Value::String(tail(t, 600)));
                }
            }
        }
        _ => copy(&mut m, &["filePath", "type", "numFiles"]),
    }
    ((!m.is_empty()).then_some(Value::Object(m)), ok)
}

fn compact_extra(ev: &str, p: &Value) -> Option<Value> {
    match ev {
        "UserPromptSubmit" => Some(json!({ "prompt": head(s(p, "prompt")?, 200) })),
        "SubagentStop" => Some(json!({
            "agent_transcript_path": s(p, "agent_transcript_path"),
            "last_message": s(p, "last_assistant_message").map(|t| head(t, 300)),
        })),
        "SessionStart" => Some(json!({ "source": s(p, "source"), "model": s(p, "model") })),
        "SessionEnd" => Some(json!({ "reason": s(p, "reason") })),
        _ => None,
    }
}

fn line_len(e: &RawEvent) -> usize {
    serde_json::to_string(e)
        .map(|l| l.len())
        .unwrap_or(usize::MAX)
}

/// Enforce the 8 KiB cap: drop resp tails, then extra, then resp, then input.
fn shrink(e: &mut RawEvent) {
    if line_len(e) <= MAX_LINE {
        return;
    }
    if let Some(Value::Object(m)) = e.resp.as_mut() {
        m.remove("stdout_tail");
        m.remove("stderr_tail");
    }
    if line_len(e) <= MAX_LINE {
        return;
    }
    e.extra = None;
    if line_len(e) <= MAX_LINE {
        return;
    }
    e.resp = None;
    if line_len(e) <= MAX_LINE {
        return;
    }
    e.input = None;
}

/// Turn a Claude Code hook payload into a compact RawEvent.
pub fn compact(payload: &Value, ts: f64) -> Option<RawEvent> {
    let sid = s(payload, "session_id")?.to_string();
    let ev = s(payload, "hook_event_name")?.to_string();
    let tool = s(payload, "tool_name").map(str::to_string);
    let input = payload.get("tool_input").and_then(compact_input);
    let is_post = ev == "PostToolUse" || ev == "PostToolUseFailure";
    let mut resp = None;
    let mut ok = None;
    if is_post {
        let mut good = ev != "PostToolUseFailure";
        if let Some(r) = payload.get("tool_response") {
            let (c, rok) = compact_resp(tool.as_deref().unwrap_or(""), r);
            resp = c;
            good &= rok;
        }
        ok = Some(good);
    }
    let mut e = RawEvent {
        ts,
        extra: compact_extra(&ev, payload),
        ev,
        sid,
        aid: s(payload, "agent_id").map(str::to_string),
        atype: s(payload, "agent_type").map(str::to_string),
        cwd: s(payload, "cwd").map(str::to_string),
        tool,
        tuid: s(payload, "tool_use_id").map(str::to_string),
        input,
        resp,
        dur_ms: payload.get("duration_ms").and_then(Value::as_f64),
        ok,
    };
    shrink(&mut e);
    Some(e)
}

/// Append one line to `log_path` under an exclusive lock, rotating above `rotate_at` bytes.
pub(crate) fn append_line(log_path: &Path, line: &str, rotate_at: u64) -> anyhow::Result<()> {
    if let Some(dir) = log_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = OpenOptions::new()
        .append(true)
        .create(true)
        .open(log_path)?;
    f.lock()?;
    let res = (|| -> anyhow::Result<()> {
        if f.metadata()?.len() > rotate_at {
            let dir = log_path.parent().unwrap_or(Path::new("."));
            let mut n = now_secs() as u64;
            let mut dst = dir.join(format!("events.{n}.jsonl"));
            while dst.exists() {
                n += 1;
                dst = dir.join(format!("events.{n}.jsonl"));
            }
            std::fs::rename(log_path, &dst)?;
            // Keep writing to the original handle only if we cannot reopen; normally reopen.
            f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(log_path)?;
            f.lock()?;
        }
        let mut buf = String::with_capacity(line.len() + 1);
        buf.push_str(line);
        buf.push('\n');
        f.write_all(buf.as_bytes())?;
        Ok(())
    })();
    let _ = f.unlock();
    res
}

/// Read one payload from `stdin` and append it to `log_path`. Callers ignore the error and exit 0.
pub fn run_hook(log_path: &Path, stdin: impl Read) -> anyhow::Result<()> {
    run_hook_with(log_path, stdin, ROTATE_BYTES)
}

pub(crate) fn run_hook_with(
    log_path: &Path,
    mut stdin: impl Read,
    rotate_at: u64,
) -> anyhow::Result<()> {
    let mut buf = Vec::new();
    stdin.read_to_end(&mut buf)?;
    let payload: Value = serde_json::from_slice(&buf)?;
    let Some(e) = compact(&payload, now_secs()) else {
        return Ok(());
    };
    append_line(log_path, &serde_json::to_string(&e)?, rotate_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(v: Value) -> RawEvent {
        compact(&v, 1.0).unwrap()
    }

    #[test]
    fn main_vs_subagent() {
        let m = c(json!({"session_id":"s","hook_event_name":"Stop","cwd":"/x","weird":1}));
        assert_eq!((m.aid, m.atype, m.cwd.as_deref()), (None, None, Some("/x")));
        let a = c(
            json!({"session_id":"s","hook_event_name":"SubagentStart","agent_id":"a1","agent_type":"Explore"}),
        );
        assert_eq!(a.aid.as_deref(), Some("a1"));
        assert_eq!(a.atype.as_deref(), Some("Explore"));
    }

    #[test]
    fn missing_ids_none() {
        assert!(compact(&json!({"hook_event_name":"Stop"}), 1.0).is_none());
        assert!(compact(&json!({"session_id":"s"}), 1.0).is_none());
    }

    #[test]
    fn pre_read_edit() {
        let e = c(
            json!({"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Read","tool_use_id":"t1",
            "tool_input":{"file_path":"/a.rs","content":"BIG","prompt":"no"}}),
        );
        assert_eq!(e.tool.as_deref(), Some("Read"));
        assert_eq!(e.tuid.as_deref(), Some("t1"));
        assert_eq!(e.input, Some(json!({"file_path":"/a.rs"})));
        assert!(e.ok.is_none() && e.resp.is_none());
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Edit","duration_ms":12.5,
            "tool_input":{"file_path":"/a.rs","old_string":"x","new_string":"y"},
            "tool_response":{"filePath":"/a.rs","type":"update","structuredPatch":"huge"}}),
        );
        assert_eq!(e.ok, Some(true));
        assert_eq!(e.dur_ms, Some(12.5));
        assert_eq!(e.resp, Some(json!({"filePath":"/a.rs","type":"update"})));
        assert_eq!(e.input, Some(json!({"file_path":"/a.rs"})));
    }

    #[test]
    fn bash_rules() {
        let long = "x".repeat(1000);
        let e = c(
            json!({"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Bash",
            "tool_input":{"command":long}}),
        );
        let cmd = e.input.unwrap()["command"].as_str().unwrap().len();
        assert_eq!(cmd, 300);
        let out = format!("{}END", "o".repeat(1000));
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_response":{"stdout":out,"stderr":"e","exitCode":1,"interrupted":false}}),
        );
        assert_eq!(e.ok, Some(false));
        let r = e.resp.unwrap();
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["stdout_tail"].as_str().unwrap().len(), 600);
        assert!(r["stdout_tail"].as_str().unwrap().ends_with("END"));
        assert_eq!(r["stderr_tail"], "e");
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_response":{"stdout":"hi","exit_code":0}}),
        );
        assert_eq!(e.ok, Some(true));
    }

    #[test]
    fn agent_tool() {
        let e = c(
            json!({"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Agent",
            "tool_input":{"description":"d","prompt":"SECRET","subagent_type":"x","isolation":"worktree","run_in_background":true}}),
        );
        let i = e.input.unwrap();
        assert!(i.get("prompt").is_none());
        assert_eq!(i["isolation"], "worktree");
        assert_eq!(i["run_in_background"], true);
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Task",
            "tool_response":{"agentId":"a9","status":"completed","content":"long","totalTokens":5}}),
        );
        assert_eq!(
            e.resp,
            Some(json!({"agentId":"a9","status":"completed","totalTokens":5}))
        );
    }

    #[test]
    fn string_response_is_failure() {
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Read",
            "tool_response":"e".repeat(500)}),
        );
        assert_eq!(e.ok, Some(false));
        assert_eq!(e.resp.unwrap()["error"].as_str().unwrap().len(), 300);
        let e =
            c(json!({"session_id":"s","hook_event_name":"PostToolUseFailure","tool_name":"Read"}));
        assert_eq!(e.ok, Some(false));
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Read",
            "tool_response":{"is_error":true}}),
        );
        assert_eq!(e.ok, Some(false));
    }

    #[test]
    fn extras() {
        let e = c(
            json!({"session_id":"s","hook_event_name":"UserPromptSubmit","prompt":"p".repeat(500)}),
        );
        assert_eq!(e.extra.unwrap()["prompt"].as_str().unwrap().len(), 200);
        let e = c(
            json!({"session_id":"s","hook_event_name":"SubagentStop","agent_id":"a",
            "agent_transcript_path":"/t","last_assistant_message":"m".repeat(400)}),
        );
        let x = e.extra.unwrap();
        assert_eq!(x["agent_transcript_path"], "/t");
        assert_eq!(x["last_message"].as_str().unwrap().len(), 300);
        let e = c(
            json!({"session_id":"s","hook_event_name":"SessionStart","source":"startup","model":"m"}),
        );
        assert_eq!(e.extra, Some(json!({"source":"startup","model":"m"})));
        let e = c(json!({"session_id":"s","hook_event_name":"SessionEnd","reason":"clear"}));
        assert_eq!(e.extra, Some(json!({"reason":"clear"})));
    }

    #[test]
    fn size_cap() {
        let big = "z".repeat(5000);
        let e = c(
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_input":{"command":"ls","pattern":big.clone(),"url":big.clone()},
            "tool_response":{"stdout":"o".repeat(600),"stderr":"e","exit_code":0}}),
        );
        assert!(serde_json::to_string(&e).unwrap().len() <= MAX_LINE);
        assert!(e.resp.is_none() || e.resp.unwrap().get("stdout_tail").is_none());
        let e = c(json!({"session_id":"s","hook_event_name":"SubagentStop",
            "agent_transcript_path":"p".repeat(9000)}));
        assert!(serde_json::to_string(&e).unwrap().len() <= MAX_LINE);
        assert!(e.extra.is_none());
    }

    #[test]
    fn run_hook_appends_one_line() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("a/b/events.jsonl");
        let p = br#"{"session_id":"s","hook_event_name":"Stop"}"#;
        run_hook(&log, &p[..]).unwrap();
        run_hook(&log, &p[..]).unwrap();
        let t = std::fs::read_to_string(&log).unwrap();
        assert_eq!(t.lines().count(), 2);
        let e: RawEvent = serde_json::from_str(t.lines().next().unwrap()).unwrap();
        assert_eq!(e.sid, "s");
        // Garbage and id-less payloads write nothing.
        assert!(run_hook(&log, &b"nope"[..]).is_err());
        run_hook(&log, &b"{}"[..]).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    }

    #[test]
    fn concurrent_appends() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("events.jsonl");
        let hs: Vec<_> = (0..8)
            .map(|t| {
                let log = log.clone();
                std::thread::spawn(move || {
                    for i in 0..200 {
                        let p = json!({"session_id":format!("s{t}"),"hook_event_name":"UserPromptSubmit",
                            "prompt":format!("{i}{}", "x".repeat(2000))});
                        run_hook(&log, p.to_string().as_bytes()).unwrap();
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let t = std::fs::read_to_string(&log).unwrap();
        assert_eq!(t.lines().count(), 1600);
        for l in t.lines() {
            serde_json::from_str::<RawEvent>(l).unwrap();
        }
    }

    #[test]
    fn rotation() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("events.jsonl");
        let p = br#"{"session_id":"s","hook_event_name":"Stop"}"#;
        for _ in 0..10 {
            run_hook_with(&log, &p[..], 300).unwrap();
        }
        let rotated: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("events.") && n != "events.jsonl")
            .collect();
        assert!(!rotated.is_empty(), "no rotation happened");
        let mut total = 0;
        for e in std::fs::read_dir(d.path()).unwrap() {
            let t = std::fs::read_to_string(e.unwrap().path()).unwrap();
            for l in t.lines() {
                serde_json::from_str::<RawEvent>(l).unwrap();
                total += 1;
            }
        }
        assert_eq!(total, 10);
        assert!(log.exists());
    }
}
