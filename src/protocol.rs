//! Server → viewer JSON. Owned by the orchestrator: change only with a docs/SPEC.md update.
//! All times are unix seconds (f64). All ids are strings, stable for the life of a session.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub cwd: Option<String>,
    pub repo: Option<String>,
    pub started: f64,
    pub last: f64,
    /// First user prompt, truncated to 120 chars.
    pub title: Option<String>,
    pub live: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    /// Has an open tool slice, or is generating.
    Running,
    /// Waiting on child threads it forked (join wait).
    Joining,
    /// Holds unmerged edits to a file another unmerged thread also edited and a conflict was seen.
    Blocked,
    Done,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Thread {
    /// "T0" for the main agent, then "T1", "T2"... in spawn order.
    pub id: String,
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    /// Human label: the Agent tool's `description`, else agent_type, else "main".
    pub label: String,
    pub parent: Option<String>,
    pub group: Option<String>,
    /// Worktree name (dir name) when the thread runs in a non-main worktree.
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub start: f64,
    pub end: Option<f64>,
    pub state: ThreadState,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SliceKind {
    Read,
    Edit,
    Bash,
    Search,
    Web,
    Agent,
    Test,
    Other,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Slice {
    /// tool_use_id when known.
    pub id: String,
    pub thread: String,
    pub kind: SliceKind,
    pub tool: String,
    /// Short label, e.g. "Edit client.ts", "Bash npm test".
    pub label: String,
    pub start: f64,
    pub end: Option<f64>,
    pub ok: Option<bool>,
    /// Compacted input/response for the details panel.
    pub detail: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Fork {
    pub id: String,
    pub parent: String,
    pub child: String,
    pub t: f64,
    /// When the child stopped (SubagentStop).
    pub join_t: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Merge {
    /// "merge:<branch>"
    pub id: String,
    pub branch: String,
    pub thread: Option<String>,
    /// Thread finished with unmerged commits on its branch.
    pub queued_t: Option<f64>,
    /// A rebase of this branch was seen (Bash `git rebase`).
    pub rebase_t: Option<f64>,
    pub merged_t: Option<f64>,
    pub conflict: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TestRun {
    pub id: String,
    pub thread: String,
    pub t: f64,
    pub end: Option<f64>,
    pub ok: Option<bool>,
    /// e.g. "41 passed, 2 failed" or the command.
    pub summary: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Hold {
    pub thread: String,
    pub from: f64,
    /// Merge time of the holder's branch, or None while unmerged.
    pub to: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileContention {
    /// "file:<repo-relative path>"
    pub id: String,
    pub path: String,
    pub holders: Vec<Hold>,
    /// A real git conflict on this path was seen.
    pub conflict: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Worktree {
    /// "wt:<name>"
    pub id: String,
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub thread: Option<String>,
    pub created: f64,
    pub removed: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Group {
    /// "G1", "G2"...
    pub id: String,
    pub parent: String,
    /// e.g. "general-purpose ×9"
    pub label: String,
    pub members: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    pub session: Option<SessionInfo>,
    pub now: f64,
    pub threads: Vec<Thread>,
    pub slices: Vec<Slice>,
    pub forks: Vec<Fork>,
    pub groups: Vec<Group>,
    pub merges: Vec<Merge>,
    pub tests: Vec<TestRun>,
    pub files: Vec<FileContention>,
    pub worktrees: Vec<Worktree>,
}

/// Same fields as Snapshot; every entity listed is an upsert keyed by `id`
/// (by `id` for all types; Thread by `id`). Entities never get deleted.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Delta {
    pub seq: u64,
    pub now: f64,
    pub session: Option<SessionInfo>,
    pub threads: Vec<Thread>,
    pub slices: Vec<Slice>,
    pub forks: Vec<Fork>,
    pub groups: Vec<Group>,
    pub merges: Vec<Merge>,
    pub tests: Vec<TestRun>,
    pub files: Vec<FileContention>,
    pub worktrees: Vec<Worktree>,
}

impl Delta {
    pub fn is_empty(&self) -> bool {
        self.session.is_none()
            && self.threads.is_empty()
            && self.slices.is_empty()
            && self.forks.is_empty()
            && self.groups.is_empty()
            && self.merges.is_empty()
            && self.tests.is_empty()
            && self.files.is_empty()
            && self.worktrees.is_empty()
    }
}
