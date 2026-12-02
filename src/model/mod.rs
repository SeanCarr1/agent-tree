//! Event-folding state model. Ticket T2. See docs/SPEC.md §3.
//!
//! `Model` owns one `Session` per session id. Git observations are remembered per repo and
//! applied to every session whose cwd is inside that repo (also to sessions that appear later).
mod session;
mod util;

use crate::event::{GitObservation, Input};
use crate::protocol::{Delta, SessionInfo, Snapshot};
pub use session::Clock;
use session::Session;
use std::collections::HashMap;

#[derive(Default)]
pub struct Model {
    sessions: HashMap<String, Session>,
    repos: HashMap<String, Vec<GitObservation>>,
    /// Max timestamp seen across all inputs.
    now: f64,
    /// Wall (or paced) clock for liveness; None = model time.
    clock: Option<Clock>,
}

impl Model {
    pub fn set_clock(&mut self, c: Option<Clock>) {
        self.clock = c;
    }
}

fn inside(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold one input. Inputs arrive roughly but not strictly in ts order.
    pub fn ingest(&mut self, input: &Input) {
        self.now = self.now.max(input.ts());
        match input {
            Input::Raw(e) => {
                let s = self
                    .sessions
                    .entry(e.sid.clone())
                    .or_insert_with(|| Session::new(&e.sid, e.ts));
                s.ingest(e);
                if s.repo.is_none()
                    && let Some(cwd) = s.cwd()
                    && let Some(repo) = self
                        .repos
                        .keys()
                        .filter(|r| inside(cwd, r))
                        .max_by_key(|r| r.len())
                {
                    s.repo = Some(repo.clone());
                    for o in &self.repos[repo] {
                        s.apply_git(o);
                    }
                }
            }
            Input::Git(o) => {
                self.repos
                    .entry(o.repo.clone())
                    .or_default()
                    .push(o.clone());
                let all = &self.repos[&o.repo];
                for s in self.sessions.values_mut() {
                    if s.repo.as_deref() == Some(&o.repo) {
                        s.apply_git(o);
                    } else if s.repo.is_none() && s.cwd().is_some_and(|c| inside(c, &o.repo)) {
                        s.repo = Some(o.repo.clone());
                        for p in all {
                            s.apply_git(p);
                        }
                    }
                }
            }
        }
    }

    /// Sorted by `last`, newest first.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = self
            .sessions
            .values()
            .map(|s| s.session_info(self.now, self.clock))
            .collect();
        v.sort_by(|a, b| b.last.total_cmp(&a.last).then_with(|| a.id.cmp(&b.id)));
        v
    }

    pub fn snapshot(&self, sid: &str) -> Option<Snapshot> {
        Some(self.sessions.get(sid)?.snapshot(self.now, self.clock))
    }

    /// Entities of this session changed since the previous call (or since creation).
    /// None for an unknown session, or when nothing (not even `now`) changed.
    pub fn take_delta(&mut self, sid: &str) -> Option<Delta> {
        let (now, clock) = (self.now, self.clock);
        self.sessions.get_mut(sid)?.take_delta(now, clock)
    }
}
