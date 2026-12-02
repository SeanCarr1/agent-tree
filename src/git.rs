//! Git watcher. Ticket T3. See SPEC.md §4.
use crate::event::GitObservation;
use std::path::{Path, PathBuf};

/// Main worktree root of the repo containing `cwd` (resolves linked worktrees to the main one).
pub fn find_repo_root(_cwd: &Path) -> Option<PathBuf> {
    todo!("T3")
}

pub struct GitWatcher {}

impl GitWatcher {
    pub fn new(_repo_root: &Path) -> Self {
        todo!("T3")
    }
    /// Returns Some when worktrees, the main head, or merged branches changed since last poll.
    pub fn poll(&mut self, _ts: f64) -> anyhow::Result<Option<GitObservation>> {
        todo!("T3")
    }
}
