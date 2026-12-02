//! Per-session folding state. See docs/SPEC.md §3.
use super::util::*;
use crate::event::{GitObservation, RawEvent};
use crate::protocol::*;
use serde_json::{Value, json};
use std::collections::HashMap;

const GROUP_GAP: f64 = 10.0;
const LIVE_WINDOW: f64 = 600.0;
/// Demo/replay: a session whose last event was a `Stop` is finished after this much quiet.
const STOP_IDLE: f64 = 60.0;

/// The clock `SessionInfo.live` is judged against. `None` in `Model` means model time.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub now: f64,
    /// Paced (demo/replay) mode: a trailing `Stop` followed by silence ends liveness.
    pub paced: bool,
}

/// Dirty set over a Vec index space: O(1) mark, sorted drain.
#[derive(Default)]
struct Dirty {
    flag: Vec<bool>,
    list: Vec<usize>,
}

impl Dirty {
    fn mark(&mut self, i: usize) {
        if self.flag.len() <= i {
            self.flag.resize(i + 1, false);
        }
        if !self.flag[i] {
            self.flag[i] = true;
            self.list.push(i);
        }
    }
    fn drain(&mut self) -> Vec<usize> {
        let mut l = std::mem::take(&mut self.list);
        for &i in &l {
            self.flag[i] = false;
        }
        l.sort_unstable();
        l
    }
}

struct ThreadRec {
    t: Thread,
    last_ts: f64,
    /// Indices of currently open slices.
    open: Vec<usize>,
    kids: Vec<usize>,
    /// Forked children that are not done yet.
    children_open: u32,
    last_ok: Option<bool>,
    stopped: bool,
    cwd: Option<String>,
    held: Vec<usize>,
    agent_slice: Option<usize>,
    fork: Option<usize>,
}

#[derive(Default)]
struct SliceMeta {
    /// Child thread claimed by this Agent slice.
    child: Option<usize>,
    test: Option<usize>,
}

struct FileRec {
    path: String,
    /// (thread idx, first edit)
    holders: Vec<(usize, f64)>,
    conflict: bool,
    /// Sticky: set once >= 2 holders overlapped.
    visible: bool,
}

#[derive(Default)]
pub struct Session {
    id: String,
    started: f64,
    last: f64,
    title: Option<String>,
    cwd: Option<String>,
    pub(super) repo: Option<String>,
    ended: bool,
    last_was_stop: bool,
    threads: Vec<ThreadRec>,
    by_aid: HashMap<String, usize>,
    slices: Vec<Slice>,
    smeta: Vec<SliceMeta>,
    by_id: HashMap<String, usize>,
    seq: u64,
    forks: Vec<Fork>,
    groups: Vec<Group>,
    merges: Vec<Merge>,
    merge_by_branch: HashMap<String, usize>,
    tests: Vec<TestRun>,
    files: Vec<FileRec>,
    file_by_path: HashMap<String, usize>,
    worktrees: Vec<Worktree>,
    wt_by_path: HashMap<String, usize>,
    open_agents: Vec<usize>,
    agent_links: HashMap<String, (usize, usize)>,
    branch_thread: HashMap<String, usize>,
    d_threads: Dirty,
    d_slices: Dirty,
    d_forks: Dirty,
    d_groups: Dirty,
    d_merges: Dirty,
    d_tests: Dirty,
    d_files: Dirty,
    d_wts: Dirty,
    last_info: Option<SessionInfo>,
    delta_seq: u64,
    last_now: f64,
}

impl Session {
    pub fn new(id: &str, ts: f64) -> Self {
        let mut s = Session {
            id: id.to_string(),
            started: ts,
            last: ts,
            last_now: f64::NEG_INFINITY,
            ..Default::default()
        };
        s.push_thread(None, None, "main".into(), ts);
        s
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    fn push_thread(
        &mut self,
        aid: Option<&str>,
        atype: Option<&str>,
        label: String,
        ts: f64,
    ) -> usize {
        let idx = self.threads.len();
        self.threads.push(ThreadRec {
            t: Thread {
                id: format!("T{idx}"),
                agent_id: aid.map(String::from),
                agent_type: atype.map(String::from),
                label,
                parent: None,
                group: None,
                worktree: None,
                branch: None,
                start: ts,
                end: None,
                state: ThreadState::Running,
            },
            last_ts: ts,
            open: vec![],
            kids: vec![],
            children_open: 0,
            last_ok: None,
            stopped: false,
            cwd: None,
            held: vec![],
            agent_slice: None,
            fork: None,
        });
        self.d_threads.mark(idx);
        idx
    }

    // ---- threads -------------------------------------------------------

    fn slice_desc(&self, sidx: usize) -> Option<String> {
        str_field(
            self.slices[sidx].detail.as_ref()?.get("input"),
            "description",
        )
        .map(String::from)
    }

    fn thread_for_aid(&mut self, aid: &str, atype: Option<&str>, ts: f64) -> usize {
        if let Some(&i) = self.by_aid.get(aid) {
            let r = &mut self.threads[i];
            if r.t.agent_type.is_none() && atype.is_some() {
                r.t.agent_type = atype.map(String::from);
                self.d_threads.mark(i);
            }
            return i;
        }
        // Definitive link (Agent response named this agent) or heuristic match.
        let mut link = self.agent_links.get(aid).copied();
        if link.is_none() {
            link = self.open_agents.iter().rev().find_map(|&s| {
                let m = &self.smeta[s];
                let st = str_field(
                    self.slices[s].detail.as_ref()?.get("input"),
                    "subagent_type",
                );
                (m.child.is_none() && (st.is_none() || st == atype))
                    .then(|| (self.thread_idx(&self.slices[s].thread), s))
            });
        }
        let (parent, slice) = link.map_or((0, None), |(p, s)| (p, Some(s)));
        let label = slice
            .and_then(|s| self.slice_desc(s))
            .or_else(|| atype.map(String::from))
            .unwrap_or_else(|| "agent".into());
        let idx = self.push_thread(Some(aid), atype, label, ts);
        self.by_aid.insert(aid.to_string(), idx);
        if let Some(s) = slice {
            self.smeta[s].child = Some(idx);
            self.open_agents.retain(|&x| x != s);
            self.threads[idx].agent_slice = Some(s);
        }
        let ptid = self.threads[parent].t.id.clone();
        self.threads[idx].t.parent = Some(ptid.clone());
        self.threads[parent].kids.push(idx);
        self.threads[parent].children_open += 1;
        self.threads[idx].fork = Some(self.forks.len());
        self.d_forks.mark(self.forks.len());
        self.forks.push(Fork {
            id: format!("F{}", self.threads[idx].t.id),
            parent: ptid,
            child: self.threads[idx].t.id.clone(),
            t: ts,
            join_t: None,
        });
        self.regroup(parent);
        idx
    }

    fn thread_idx(&self, tid: &str) -> usize {
        tid[1..].parse().unwrap_or(0)
    }

    /// Agent tool response named `aid`: slice `sidx` on thread `pidx` is its parent.
    fn link_definitive(&mut self, aid: &str, pidx: usize, sidx: usize) {
        self.agent_links.insert(aid.to_string(), (pidx, sidx));
        let Some(&t) = self.by_aid.get(aid) else {
            return;
        };
        if t == pidx {
            return;
        }
        if let Some(os) = self.threads[t].agent_slice
            && os != sidx
        {
            self.smeta[os].child = None;
        }
        self.smeta[sidx].child = Some(t);
        self.open_agents.retain(|&x| x != sidx);
        self.threads[t].agent_slice = Some(sidx);
        if let Some(d) = self.slice_desc(sidx) {
            self.threads[t].t.label = d;
        }
        let old = self.thread_idx(self.threads[t].t.parent.as_deref().unwrap_or("T0"));
        if old != pidx {
            self.threads[old].kids.retain(|&k| k != t);
            self.threads[pidx].kids.push(t);
            if self.threads[t].t.end.is_none() {
                self.threads[old].children_open -= 1;
                self.threads[pidx].children_open += 1;
            }
            let ptid = self.threads[pidx].t.id.clone();
            self.threads[t].t.parent = Some(ptid.clone());
            if let Some(f) = self.threads[t].fork {
                self.forks[f].parent = ptid;
                self.d_forks.mark(f);
            }
            self.regroup(old);
            self.regroup(pidx);
        }
        self.d_threads.mark(t);
    }

    fn regroup(&mut self, p: usize) {
        let mut by_type: Vec<(Option<String>, Vec<usize>)> = vec![];
        for &k in &self.threads[p].kids {
            let ty = self.threads[k].t.agent_type.clone();
            match by_type.iter_mut().find(|(t, _)| *t == ty) {
                Some((_, v)) => v.push(k),
                None => by_type.push((ty, vec![k])),
            }
        }
        let mut assign: HashMap<usize, String> = HashMap::new();
        for (ty, mut kids) in by_type {
            kids.sort_by(|&a, &b| {
                self.threads[a]
                    .t
                    .start
                    .total_cmp(&self.threads[b].t.start)
                    .then(a.cmp(&b))
            });
            let mut clusters: Vec<Vec<usize>> = vec![];
            for k in kids {
                let start = self.threads[k].t.start;
                match clusters.last_mut() {
                    Some(c) if start - self.threads[*c.last().unwrap()].t.start <= GROUP_GAP => {
                        c.push(k)
                    }
                    _ => clusters.push(vec![k]),
                }
            }
            for c in clusters {
                let existing = c
                    .iter()
                    .filter_map(|&k| self.threads[k].t.group.as_deref())
                    .filter_map(|g| g[1..].parse::<usize>().ok())
                    .min();
                if c.len() < 3 && existing.is_none() {
                    continue;
                }
                let members: Vec<String> =
                    c.iter().map(|&k| self.threads[k].t.id.clone()).collect();
                let label = format!("{} ×{}", ty.as_deref().unwrap_or("agent"), c.len());
                let gi = match existing {
                    Some(n) => n - 1,
                    None => {
                        self.groups.push(Group {
                            id: format!("G{}", self.groups.len() + 1),
                            parent: self.threads[p].t.id.clone(),
                            label: String::new(),
                            members: vec![],
                        });
                        self.groups.len() - 1
                    }
                };
                let g = &mut self.groups[gi];
                if g.members != members || g.label != label {
                    g.members = members;
                    g.label = label;
                    self.d_groups.mark(gi);
                }
                for &k in &c {
                    assign.insert(k, self.groups[gi].id.clone());
                }
            }
        }
        for i in 0..self.threads[p].kids.len() {
            let k = self.threads[p].kids[i];
            let g = assign.remove(&k);
            if self.threads[k].t.group != g {
                self.threads[k].t.group = g;
                self.d_threads.mark(k);
            }
        }
    }

    // ---- worktrees / branches -----------------------------------------

    fn find_worktree(&self, cwd: &str) -> Option<(String, String, Option<String>)> {
        let inside = |p: &str| {
            cwd == p || (cwd.starts_with(p) && cwd.as_bytes().get(p.len()) == Some(&b'/'))
        };
        let best = self
            .worktrees
            .iter()
            .filter(|w| inside(w.path.trim_end_matches('/')))
            .max_by_key(|w| w.path.len());
        if let Some(w) = best {
            return Some((w.name.clone(), w.path.clone(), w.branch.clone()));
        }
        const PAT: &str = "/.claude/worktrees/";
        let i = cwd.find(PAT)? + PAT.len();
        let name = cwd[i..].split('/').next().filter(|n| !n.is_empty())?;
        Some((
            name.to_string(),
            cwd[..i + name.len()].to_string(),
            Some(format!("worktree-{name}")),
        ))
    }

    fn bind(&mut self, t: usize, cwd: &str) {
        let Some((name, path, branch)) = self.find_worktree(cwd) else {
            return;
        };
        let r = &mut self.threads[t];
        if r.t.worktree.as_deref() != Some(&name) || r.t.branch != branch {
            r.t.worktree = Some(name);
            r.t.branch = branch.clone();
            self.d_threads.mark(t);
        }
        if let Some(&w) = self.wt_by_path.get(&path)
            && self.worktrees[w].thread.is_none()
        {
            self.worktrees[w].thread = Some(self.threads[t].t.id.clone());
            self.d_wts.mark(w);
        }
        if let Some(b) = branch {
            self.branch_thread.entry(b.clone()).or_insert(t);
            if let Some(&m) = self.merge_by_branch.get(&b)
                && self.merges[m].thread.is_none()
            {
                self.merges[m].thread = Some(self.threads[t].t.id.clone());
                self.d_merges.mark(m);
            }
            if self.threads[t].t.end.is_some() {
                self.queue_merge(t);
            }
        }
    }

    fn merge_entry(&mut self, branch: &str) -> usize {
        if let Some(&i) = self.merge_by_branch.get(branch) {
            self.d_merges.mark(i);
            return i;
        }
        let i = self.merges.len();
        self.merges.push(Merge {
            id: format!("merge:{branch}"),
            branch: branch.to_string(),
            thread: self
                .branch_thread
                .get(branch)
                .map(|&t| self.threads[t].t.id.clone()),
            queued_t: None,
            rebase_t: None,
            merged_t: None,
            conflict: false,
        });
        self.merge_by_branch.insert(branch.to_string(), i);
        self.d_merges.mark(i);
        i
    }

    fn queue_merge(&mut self, t: usize) {
        let (Some(b), Some(end)) = (self.threads[t].t.branch.clone(), self.threads[t].t.end) else {
            return;
        };
        let m = self.merge_entry(&b);
        if self.merges[m].queued_t.is_none() {
            self.merges[m].queued_t = Some(end);
        }
        if self.merges[m].thread.is_none() {
            self.merges[m].thread = Some(self.threads[t].t.id.clone());
        }
    }

    fn mark_merged(&mut self, branch: &str, ts: f64) {
        let m = self.merge_entry(branch);
        if self.merges[m].merged_t.is_none() {
            self.merges[m].merged_t = Some(ts);
        }
        for t in 0..self.threads.len() {
            if self.threads[t].t.branch.as_deref() == Some(branch) {
                for i in 0..self.threads[t].held.len() {
                    let f = self.threads[t].held[i];
                    self.touch_file(f);
                }
            }
        }
    }

    fn is_known_branch(&self, b: &str) -> bool {
        self.branch_thread.contains_key(b)
            || self.merge_by_branch.contains_key(b)
            || self
                .worktrees
                .iter()
                .any(|w| w.branch.as_deref() == Some(b))
    }

    pub fn apply_git(&mut self, o: &GitObservation) {
        let mut seen = std::collections::HashSet::new();
        for wt in o.worktrees.iter().filter(|w| !w.is_main) {
            seen.insert(wt.path.clone());
            match self.wt_by_path.get(&wt.path) {
                Some(&i) => {
                    let w = &mut self.worktrees[i];
                    if w.branch != wt.branch || w.removed.is_some() {
                        w.branch = wt.branch.clone();
                        w.removed = None;
                        self.d_wts.mark(i);
                    }
                }
                None => {
                    let name = basename(&wt.path).to_string();
                    let i = self.worktrees.len();
                    self.worktrees.push(Worktree {
                        id: format!("wt:{name}"),
                        name,
                        path: wt.path.clone(),
                        branch: wt.branch.clone(),
                        thread: None,
                        created: o.ts,
                        removed: None,
                    });
                    self.wt_by_path.insert(wt.path.clone(), i);
                    self.d_wts.mark(i);
                }
            }
        }
        for (i, w) in self.worktrees.iter_mut().enumerate() {
            if w.removed.is_none() && !seen.contains(&w.path) {
                w.removed = Some(o.ts);
                self.d_wts.mark(i);
            }
        }
        for m in &o.merged {
            self.mark_merged(&m.branch, o.ts);
        }
        for t in 0..self.threads.len() {
            if let Some(c) = self.threads[t].cwd.clone() {
                self.bind(t, &c);
            }
        }
    }

    // ---- contention ----------------------------------------------------

    fn file_idx(&mut self, path: &str) -> usize {
        if let Some(&i) = self.file_by_path.get(path) {
            return i;
        }
        let i = self.files.len();
        self.files.push(FileRec {
            path: path.into(),
            holders: vec![],
            conflict: false,
            visible: false,
        });
        self.file_by_path.insert(path.into(), i);
        i
    }

    fn hold_to(&self, t: usize) -> Option<f64> {
        let b = self.threads[t].t.branch.as_ref()?;
        self.merges[*self.merge_by_branch.get(b)?].merged_t
    }

    fn overlapping(&self, f: usize) -> bool {
        let mut iv: Vec<(f64, f64)> = self.files[f]
            .holders
            .iter()
            .map(|&(t, from)| (from, self.hold_to(t).unwrap_or(f64::INFINITY)))
            .collect();
        iv.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut max_to = f64::NEG_INFINITY;
        for (from, to) in iv {
            if from <= max_to {
                return true;
            }
            max_to = max_to.max(to);
        }
        false
    }

    fn touch_file(&mut self, f: usize) {
        if !self.files[f].visible && self.overlapping(f) {
            self.files[f].visible = true;
        }
        self.d_files.mark(f);
    }

    fn record_hold(&mut self, t: usize, path: &str, ts: f64) {
        if self.threads[t].t.branch.is_none() {
            return;
        }
        let root = self.find_worktree_root(t);
        let rel = match root.as_deref().and_then(|r| path.strip_prefix(r)) {
            Some(rest) => rest.trim_start_matches('/'),
            None => path,
        };
        let f = self.file_idx(rel);
        match self.files[f].holders.iter_mut().find(|h| h.0 == t) {
            Some(h) => h.1 = h.1.min(ts),
            None => {
                self.files[f].holders.push((t, ts));
                self.threads[t].held.push(f);
            }
        }
        self.touch_file(f);
    }

    fn find_worktree_root(&self, t: usize) -> Option<String> {
        let cwd = self.threads[t].cwd.as_deref()?;
        self.find_worktree(cwd).map(|(_, p, _)| p)
    }

    // ---- slices --------------------------------------------------------

    fn detail(input: Option<&Value>, resp: Option<&Value>) -> Value {
        json!({"input": input.cloned().unwrap_or(Value::Null), "resp": resp.cloned().unwrap_or(Value::Null)})
    }

    fn command_effects(&mut self, t: usize, cmd: &str, ts: f64) {
        if cmd.contains("git rebase") {
            let named = cmd
                .split_whitespace()
                .find(|w| self.is_known_branch(w))
                .map(String::from);
            if let Some(b) = named.or_else(|| self.threads[t].t.branch.clone()) {
                let m = self.merge_entry(&b);
                self.merges[m].rebase_t = Some(self.merges[m].rebase_t.map_or(ts, |r| r.max(ts)));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_slice(
        &mut self,
        t: usize,
        id: String,
        tool: &str,
        input: Option<&Value>,
        resp: Option<&Value>,
        start: f64,
        end: Option<f64>,
        ok: Option<bool>,
    ) -> usize {
        let kind = slice_kind(tool, input);
        let idx = self.slices.len();
        self.slices.push(Slice {
            id: id.clone(),
            thread: self.threads[t].t.id.clone(),
            kind,
            tool: tool.to_string(),
            label: slice_label(tool, input),
            start,
            end,
            ok,
            detail: Some(Self::detail(input, resp)),
        });
        self.smeta.push(SliceMeta::default());
        self.by_id.insert(id.clone(), idx);
        self.d_slices.mark(idx);
        if end.is_none() {
            self.threads[t].open.push(idx);
            if kind == SliceKind::Agent {
                self.open_agents.push(idx);
            }
        } else if let Some(ok) = ok {
            self.threads[t].last_ok = Some(ok);
        }
        let cmd = command(input).map(String::from);
        match kind {
            SliceKind::Edit => {
                if let Some(p) = file_path(input) {
                    self.record_hold(t, p, start);
                }
            }
            SliceKind::Test => {
                let c = cmd.as_deref().unwrap_or("");
                let ti = self.tests.len();
                self.tests.push(TestRun {
                    id: format!("test:{id}"),
                    thread: self.threads[t].t.id.clone(),
                    t: start,
                    end,
                    ok,
                    summary: test_summary(c, resp),
                });
                self.smeta[idx].test = Some(ti);
                self.d_tests.mark(ti);
            }
            _ => {}
        }
        if let Some(c) = cmd
            && tool == "Bash"
        {
            self.command_effects(t, &c, start);
            self.bash_cd(t, &c);
        }
        idx
    }

    fn bash_cd(&mut self, t: usize, cmd: &str) {
        if let Some(target) = cd_target(cmd) {
            let path = if target.starts_with('/') {
                target
            } else {
                match self.threads[t].cwd.as_deref().or(self.cwd.as_deref()) {
                    Some(c) => format!("{}/{}", c.trim_end_matches('/'), target),
                    None => return,
                }
            };
            self.bind(t, &path);
        }
    }

    fn on_pre(&mut self, t: usize, e: &RawEvent) {
        let tool = e.tool.as_deref().unwrap_or("unknown");
        let id = e.tuid.clone().unwrap_or_else(|| {
            self.seq += 1;
            format!("{}:{}", self.id, self.seq)
        });
        if let Some(&i) = self.by_id.get(&id) {
            // Pre arriving after its Post: the Pre ts is the true start.
            self.slices[i].start = e.ts;
            self.merge_input(i, e.input.as_ref(), e.ts);
            self.d_slices.mark(i);
            if let Some(ti) = self.smeta[i].test {
                self.tests[ti].t = e.ts;
                self.d_tests.mark(ti);
            }
            return;
        }
        self.create_slice(t, id, tool, e.input.as_ref(), None, e.ts, None, None);
    }

    /// Fill in input from a later event when the slice has none yet.
    fn merge_input(&mut self, i: usize, input: Option<&Value>, ts: f64) {
        let Some(input) = input else { return };
        let has = self.slices[i]
            .detail
            .as_ref()
            .is_some_and(|d| !d["input"].is_null());
        if has {
            return;
        }
        if let Some(d) = self.slices[i].detail.as_mut() {
            d["input"] = input.clone();
        }
        let tool = self.slices[i].tool.clone();
        self.slices[i].label = slice_label(&tool, Some(input));
        let kind = slice_kind(&tool, Some(input));
        self.slices[i].kind = kind;
        let t = self.thread_idx(&self.slices[i].thread);
        if kind == SliceKind::Edit
            && let Some(p) = file_path(Some(input))
        {
            self.record_hold(t, p, self.slices[i].start);
        }
        if tool == "Bash"
            && let Some(c) = command(Some(input))
        {
            self.command_effects(t, c, ts);
        }
    }

    fn on_post(&mut self, t: usize, e: &RawEvent, failure: bool) {
        let tool = e.tool.as_deref().unwrap_or("unknown");
        let ok = if failure { false } else { e.ok.unwrap_or(true) };
        let found = match &e.tuid {
            Some(id) => self.by_id.get(id).copied(),
            None => self.threads[t]
                .open
                .iter()
                .rev()
                .find(|&&s| self.slices[s].tool == tool)
                .copied(),
        };
        let i = match found {
            Some(i) => {
                let t = self.thread_idx(&self.slices[i].thread);
                self.merge_input(i, e.input.as_ref(), e.ts);
                let s = &mut self.slices[i];
                s.end = Some(e.ts);
                s.ok = Some(ok);
                if let Some(r) = &e.resp
                    && let Some(d) = s.detail.as_mut()
                {
                    d["resp"] = r.clone();
                }
                let th = &mut self.threads[t];
                if let Some(p) = th.open.iter().rposition(|&x| x == i) {
                    th.open.swap_remove(p);
                }
                th.last_ok = Some(ok);
                self.d_slices.mark(i);
                self.open_agents.retain(|&x| x != i);
                i
            }
            None => {
                let start = e.ts - e.dur_ms.unwrap_or(0.0) / 1000.0;
                let id = e.tuid.clone().unwrap_or_else(|| {
                    self.seq += 1;
                    format!("{}:{}", self.id, self.seq)
                });
                self.create_slice(
                    t,
                    id,
                    tool,
                    e.input.as_ref(),
                    e.resp.as_ref(),
                    start,
                    Some(e.ts),
                    Some(ok),
                )
            }
        };
        let st = self.thread_idx(&self.slices[i].thread);
        let input = self.slices[i].detail.as_ref().map(|d| d["input"].clone());
        let cmd = command(input.as_ref()).unwrap_or("").to_string();
        if let Some(ti) = self.smeta[i].test {
            let r = &mut self.tests[ti];
            r.end = Some(e.ts);
            r.ok = Some(ok);
            r.summary = test_summary(&cmd, e.resp.as_ref());
            self.d_tests.mark(ti);
        }
        if is_agent_tool(tool)
            && let Some(aid) = str_field(e.resp.as_ref(), "agentId")
        {
            self.link_definitive(aid, st, i);
        }
        if tool == "Bash" {
            let out = output_text(e.resp.as_ref());
            if out.contains("CONFLICT") {
                self.on_conflict(st, &cmd, &out);
            }
        }
    }

    fn on_conflict(&mut self, t: usize, cmd: &str, out: &str) {
        for p in conflict_paths(out) {
            let f = self.file_idx(&p);
            self.files[f].conflict = true;
            self.touch_file(f);
        }
        let args = merge_args(cmd);
        let branch = args
            .iter()
            .find(|a| self.is_known_branch(a))
            .or(args.first())
            .cloned()
            .or_else(|| self.threads[t].t.branch.clone());
        if let Some(b) = branch {
            let m = self.merge_entry(&b);
            self.merges[m].conflict = true;
        }
    }

    // ---- ingest --------------------------------------------------------

    pub fn ingest(&mut self, e: &RawEvent) {
        self.started = self.started.min(e.ts);
        self.last = self.last.max(e.ts);
        self.last_was_stop = e.ev == "Stop";
        if self.cwd.is_none() {
            self.cwd = e.cwd.clone();
        }
        let t = match &e.aid {
            Some(a) => self.thread_for_aid(a, e.atype.as_deref(), e.ts),
            None => 0,
        };
        if self.threads[t].last_ts < e.ts {
            self.threads[t].last_ts = e.ts;
        }
        if self.threads[t].t.start > e.ts {
            self.threads[t].t.start = e.ts;
            self.d_threads.mark(t);
            if let Some(f) = self.threads[t].fork {
                self.forks[f].t = e.ts;
                self.d_forks.mark(f);
            }
        }
        if let Some(c) = &e.cwd
            && self.threads[t].cwd.as_deref() != Some(c)
        {
            self.threads[t].cwd = Some(c.clone());
            self.bind(t, c);
        }
        self.threads[t].stopped = e.ev == "Stop";
        match e.ev.as_str() {
            "PreToolUse" => self.on_pre(t, e),
            "PostToolUse" => self.on_post(t, e, false),
            "PostToolUseFailure" => self.on_post(t, e, true),
            "UserPromptSubmit" => {
                if self.title.is_none() {
                    self.title =
                        str_field(e.extra.as_ref(), "prompt").map(|p| truncate_chars(p, 120));
                }
            }
            "SubagentStop" if t != 0 => {
                let r = &mut self.threads[t];
                if r.t.end.is_none() {
                    r.t.end = Some(e.ts);
                    self.d_threads.mark(t);
                    if let Some(f) = r.fork {
                        self.forks[f].join_t = Some(e.ts);
                        self.d_forks.mark(f);
                    }
                    let p =
                        r.t.parent
                            .as_deref()
                            .map_or(0, |x| x[1..].parse().unwrap_or(0));
                    self.threads[p].children_open = self.threads[p].children_open.saturating_sub(1);
                    self.queue_merge(t);
                }
            }
            "SessionEnd" => {
                self.ended = true;
                if self.threads[0].t.end.is_none() {
                    self.threads[0].t.end = Some(e.ts);
                    self.d_threads.mark(0);
                    self.queue_merge(0);
                }
            }
            _ => {}
        }
    }

    // ---- output --------------------------------------------------------

    fn compute_state(&self, i: usize) -> ThreadState {
        let r = &self.threads[i];
        let blocked = r.t.branch.as_ref().is_some_and(|b| {
            let merged = self
                .merge_by_branch
                .get(b)
                .is_some_and(|&m| self.merges[m].merged_t.is_some());
            !merged
                && r.held
                    .iter()
                    .any(|&f| self.files[f].conflict && self.files[f].visible)
        });
        if blocked {
            ThreadState::Blocked
        } else if r.t.end.is_some() {
            if r.last_ok == Some(false) {
                ThreadState::Failed
            } else {
                ThreadState::Done
            }
        } else if !r.open.is_empty() {
            ThreadState::Running
        } else if r.children_open > 0 {
            ThreadState::Joining
        } else if r.stopped {
            ThreadState::Done
        } else {
            // Recent activity or merely idle between calls: still alive.
            ThreadState::Running
        }
    }

    fn info(&self, now: f64, clock: Option<Clock>) -> SessionInfo {
        let live_now = clock.map_or(now, |c| c.now);
        let stop_idle = clock.is_some_and(|c| c.paced) && self.last_was_stop;
        let idle = live_now - self.last;
        let live = !self.ended && idle <= LIVE_WINDOW && !(stop_idle && idle > STOP_IDLE);
        SessionInfo {
            id: self.id.clone(),
            cwd: self.cwd.clone(),
            repo: self.repo.clone(),
            started: self.started,
            last: self.last,
            title: self.title.clone(),
            live,
        }
    }

    pub fn session_info(&self, now: f64, clock: Option<Clock>) -> SessionInfo {
        self.info(now, clock)
    }

    fn file_out(&self, f: usize) -> FileContention {
        let r = &self.files[f];
        FileContention {
            id: format!("file:{}", r.path),
            path: r.path.clone(),
            holders: r
                .holders
                .iter()
                .map(|&(t, from)| Hold {
                    thread: self.threads[t].t.id.clone(),
                    from,
                    to: self.hold_to(t),
                })
                .collect(),
            conflict: r.conflict,
        }
    }

    fn thread_out(&self, i: usize) -> Thread {
        let mut t = self.threads[i].t.clone();
        t.state = self.compute_state(i);
        t
    }

    pub fn snapshot(&self, now: f64, clock: Option<Clock>) -> Snapshot {
        Snapshot {
            session: Some(self.info(now, clock)),
            now,
            threads: (0..self.threads.len())
                .map(|i| self.thread_out(i))
                .collect(),
            slices: self.slices.clone(),
            forks: self.forks.clone(),
            groups: self.groups.clone(),
            merges: self.merges.clone(),
            tests: self.tests.clone(),
            files: (0..self.files.len())
                .filter(|&f| self.files[f].visible)
                .map(|f| self.file_out(f))
                .collect(),
            worktrees: self.worktrees.clone(),
        }
    }

    pub fn take_delta(&mut self, now: f64, clock: Option<Clock>) -> Option<Delta> {
        for i in 0..self.threads.len() {
            let s = self.compute_state(i);
            if s != self.threads[i].t.state {
                self.threads[i].t.state = s;
                self.d_threads.mark(i);
            }
        }
        let info = self.info(now, clock);
        let session = (self.last_info.as_ref() != Some(&info)).then(|| info.clone());
        let d = Delta {
            seq: self.delta_seq + 1,
            now,
            session,
            threads: self
                .d_threads
                .drain()
                .into_iter()
                .map(|i| self.threads[i].t.clone())
                .collect(),
            slices: self
                .d_slices
                .drain()
                .into_iter()
                .map(|i| self.slices[i].clone())
                .collect(),
            forks: self
                .d_forks
                .drain()
                .into_iter()
                .map(|i| self.forks[i].clone())
                .collect(),
            groups: self
                .d_groups
                .drain()
                .into_iter()
                .map(|i| self.groups[i].clone())
                .collect(),
            merges: self
                .d_merges
                .drain()
                .into_iter()
                .map(|i| self.merges[i].clone())
                .collect(),
            tests: self
                .d_tests
                .drain()
                .into_iter()
                .map(|i| self.tests[i].clone())
                .collect(),
            files: self
                .d_files
                .drain()
                .into_iter()
                .filter(|&f| self.files[f].visible)
                .map(|f| self.file_out(f))
                .collect(),
            worktrees: self
                .d_wts
                .drain()
                .into_iter()
                .map(|i| self.worktrees[i].clone())
                .collect(),
        };
        if d.is_empty() && now == self.last_now {
            return None;
        }
        self.last_info = Some(info);
        self.last_now = now;
        self.delta_seq += 1;
        Some(d)
    }
}
