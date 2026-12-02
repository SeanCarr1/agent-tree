//! Git watcher. Ticket T3. See docs/SPEC.md §4.
use crate::event::{GitObservation, MergedBranch, WorktreeInfo};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git_cmd(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    c
}

/// Main worktree root of the repo containing `cwd` (resolves linked worktrees to the main one).
pub fn find_repo_root(cwd: &Path) -> Option<PathBuf> {
    let out = git_cmd(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .output()
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    PathBuf::from(s.trim()).parent().map(|p| p.to_path_buf())
}

struct Tracked {
    first: String,
    head: String,
    merged: bool,
}

pub struct GitWatcher {
    repo: PathBuf,
    calls: Cell<u64>,
    tracked: HashMap<String, Tracked>,
    last: Option<(String, Vec<WorktreeInfo>)>,
}

impl GitWatcher {
    pub fn new(repo_root: &Path) -> Self {
        GitWatcher {
            repo: repo_root.to_path_buf(),
            calls: Cell::new(0),
            tracked: HashMap::new(),
            last: None,
        }
    }

    /// Number of git processes spawned so far.
    #[doc(hidden)]
    pub fn git_calls(&self) -> u64 {
        self.calls.get()
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<(bool, String)> {
        self.calls.set(self.calls.get() + 1);
        let out = git_cmd(&self.repo, args).output()?;
        Ok((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ))
    }

    fn list_worktrees(&self) -> anyhow::Result<Vec<WorktreeInfo>> {
        let (ok, text) = self.run(&["worktree", "list", "--porcelain"])?;
        anyhow::ensure!(ok, "git worktree list failed");
        let mut v: Vec<WorktreeInfo> = Vec::new();
        for block in text.split("\n\n") {
            let mut path = None;
            let mut head = String::new();
            let mut branch = None;
            let mut bare = false;
            for line in block.lines() {
                if let Some(p) = line.strip_prefix("worktree ") {
                    path = Some(p.to_string());
                } else if let Some(h) = line.strip_prefix("HEAD ") {
                    head = h.to_string();
                } else if let Some(b) = line.strip_prefix("branch ") {
                    branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
                } else if line == "bare" {
                    bare = true;
                }
            }
            if let Some(path) = path {
                if bare {
                    continue;
                }
                let is_main = v.is_empty();
                v.push(WorktreeInfo {
                    path,
                    branch,
                    head,
                    is_main,
                });
            }
        }
        anyhow::ensure!(!v.is_empty(), "no worktrees listed");
        Ok(v)
    }

    /// Returns Some when worktrees, the main head, or merged branches changed since last poll.
    pub fn poll(&mut self, ts: f64) -> anyhow::Result<Option<GitObservation>> {
        let worktrees = self.list_worktrees()?;
        let main = worktrees[0].clone();
        let main_branch = main.branch.clone().unwrap_or_else(|| "HEAD".to_string());
        let main_head = main.head.clone();

        // Refresh heads of known branches; start tracking worktree-* branches.
        let (ok, refs) = self.run(&[
            "for-each-ref",
            "--format=%(objectname) %(refname:short)",
            "refs/heads/",
        ])?;
        let mut heads: HashMap<String, String> = HashMap::new();
        if ok {
            for line in refs.lines() {
                if let Some((h, b)) = line.split_once(' ') {
                    heads.insert(b.to_string(), h.to_string());
                }
            }
        }
        for w in worktrees.iter().filter(|w| !w.is_main) {
            if let Some(b) = &w.branch {
                heads.insert(b.clone(), w.head.clone());
            }
        }
        let mut seen: Vec<(String, String)> = Vec::new();
        for w in worktrees.iter().filter(|w| !w.is_main) {
            if let Some(b) = &w.branch {
                seen.push((b.clone(), w.head.clone()));
            }
        }
        for (b, h) in &heads {
            if b.starts_with("worktree-") {
                seen.push((b.clone(), h.clone()));
            }
        }
        for (b, h) in seen {
            if b != main_branch {
                self.tracked.entry(b).or_insert_with(|| Tracked {
                    first: h.clone(),
                    head: h,
                    merged: false,
                });
            }
        }
        for (b, t) in self.tracked.iter_mut() {
            if !t.merged
                && let Some(h) = heads.get(b)
            {
                t.head = h.clone();
            }
        }

        // Merge detection.
        let mut candidates: Vec<(String, String)> = self
            .tracked
            .iter()
            .filter(|(b, t)| !t.merged && t.head != t.first && **b != main_branch)
            .map(|(b, t)| (b.clone(), t.head.clone()))
            .collect();
        candidates.sort();
        let mut merged = Vec::new();
        for (b, h) in candidates {
            let (is_anc, _) = self.run(&["merge-base", "--is-ancestor", &h, &main_head])?;
            if is_anc {
                if let Some(t) = self.tracked.get_mut(&b) {
                    t.merged = true;
                }
                merged.push(MergedBranch {
                    branch: b,
                    commit: h,
                    ts,
                });
            }
        }

        let sig = (main_head.clone(), worktrees.clone());
        let changed = self.last.as_ref() != Some(&sig);
        self.last = Some(sig);
        if !changed && merged.is_empty() {
            return Ok(None);
        }
        Ok(Some(GitObservation {
            ts,
            repo: self.repo.to_string_lossy().into_owned(),
            main_branch,
            main_head,
            worktrees,
            merged,
        }))
    }
}
