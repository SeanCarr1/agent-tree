#![allow(dead_code)]
use agent_tree::event::{Input, RawEvent};
use agent_tree::model::Model;
use agent_tree::protocol::*;
use std::collections::HashMap;

pub const T0: f64 = 1_700_000_000.0;
pub const REPO: &str = "/work/repo";

pub fn load(name: &str) -> Vec<Input> {
    let path = format!("{}/tests/fixtures/{name}.jsonl", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect()
}

pub fn run(inputs: &[Input]) -> Model {
    let mut m = Model::new();
    for i in inputs {
        m.ingest(i);
    }
    m
}

pub fn snap_of(name: &str) -> Snapshot {
    snap(&load(name))
}

pub fn snap(inputs: &[Input]) -> Snapshot {
    let m = run(inputs);
    let sid = m.sessions()[0].id.clone();
    m.snapshot(&sid).unwrap()
}

pub fn raw(ts: f64, ev: &str, sid: &str) -> RawEvent {
    RawEvent {
        ts: T0 + ts,
        ev: ev.into(),
        sid: sid.into(),
        aid: None,
        atype: None,
        cwd: None,
        tool: None,
        tuid: None,
        input: None,
        resp: None,
        dur_ms: None,
        ok: None,
        extra: None,
    }
}

fn upsert<T: Clone>(
    dst: &mut Vec<T>,
    idx: &mut HashMap<String, usize>,
    items: &[T],
    id: impl Fn(&T) -> String,
) {
    for it in items {
        match idx.get(&id(it)) {
            Some(&i) => dst[i] = it.clone(),
            None => {
                idx.insert(id(it), dst.len());
                dst.push(it.clone());
            }
        }
    }
}

/// Applies deltas by upsert-on-id, in order.
#[derive(Default)]
pub struct Folder {
    pub snap: Snapshot,
    idx: [HashMap<String, usize>; 8],
    pub last_seq: u64,
}

impl Folder {
    pub fn apply(&mut self, d: &Delta) {
        assert!(d.seq > self.last_seq, "seq must increase");
        self.last_seq = d.seq;
        let s = &mut self.snap;
        s.now = d.now;
        if d.session.is_some() {
            s.session = d.session.clone();
        }
        let i = &mut self.idx;
        upsert(&mut s.threads, &mut i[0], &d.threads, |x| x.id.clone());
        upsert(&mut s.slices, &mut i[1], &d.slices, |x| x.id.clone());
        upsert(&mut s.forks, &mut i[2], &d.forks, |x| x.id.clone());
        upsert(&mut s.groups, &mut i[3], &d.groups, |x| x.id.clone());
        upsert(&mut s.merges, &mut i[4], &d.merges, |x| x.id.clone());
        upsert(&mut s.tests, &mut i[5], &d.tests, |x| x.id.clone());
        upsert(&mut s.files, &mut i[6], &d.files, |x| x.id.clone());
        upsert(&mut s.worktrees, &mut i[7], &d.worktrees, |x| x.id.clone());
    }
}

/// Ingest `inputs`, taking a delta every `every` inputs (and at the end), and return the fold.
pub fn fold(inputs: &[Input], every: usize) -> (Folder, Model, String) {
    let mut m = Model::new();
    let mut f = Folder::default();
    let mut sid = String::new();
    for (n, i) in inputs.iter().enumerate() {
        m.ingest(i);
        if sid.is_empty()
            && let Some(s) = m.sessions().first()
        {
            sid = s.id.clone();
        }
        if (n + 1) % every == 0
            && !sid.is_empty()
            && let Some(d) = m.take_delta(&sid)
        {
            f.apply(&d);
        }
    }
    if let Some(d) = m.take_delta(&sid) {
        f.apply(&d);
    }
    (f, m, sid)
}

pub fn thread<'a>(s: &'a Snapshot, id: &str) -> &'a Thread {
    s.threads
        .iter()
        .find(|t| t.id == id)
        .unwrap_or_else(|| panic!("no thread {id}"))
}
pub fn slice<'a>(s: &'a Snapshot, id: &str) -> &'a Slice {
    s.slices
        .iter()
        .find(|t| t.id == id)
        .unwrap_or_else(|| panic!("no slice {id}"))
}
pub fn merge<'a>(s: &'a Snapshot, branch: &str) -> &'a Merge {
    s.merges
        .iter()
        .find(|t| t.branch == branch)
        .unwrap_or_else(|| panic!("no merge {branch}"))
}
/// Inputs with ts strictly below `T0 + t`.
pub fn before(inputs: &[Input], t: f64) -> Vec<Input> {
    inputs.iter().filter(|i| i.ts() < T0 + t).cloned().collect()
}
