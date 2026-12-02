//! Model inputs. Owned by the orchestrator: change only with a docs/SPEC.md update.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// One line of events.jsonl, written by `agent-tree hook`. See docs/SPEC.md §2.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RawEvent {
    /// Unix seconds (f64, ms precision) when the hook process ran.
    pub ts: f64,
    /// hook_event_name, e.g. "PreToolUse".
    pub ev: String,
    /// session_id.
    pub sid: String,
    /// agent_id; absent = main agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aid: Option<String>,
    /// agent_type, e.g. "Explore", "general-purpose".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// tool_name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// tool_use_id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuid: Option<String>,
    /// Compacted tool_input (docs/SPEC.md §2.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    /// Compacted tool_response (docs/SPEC.md §2.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resp: Option<Value>,
    /// duration_ms (PostToolUse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dur_ms: Option<f64>,
    /// false when the tool call failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// Event-specific extras (prompt text, last_assistant_message, agent_transcript_path...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WorktreeInfo {
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
    pub is_main: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MergedBranch {
    pub branch: String,
    /// The branch head commit that became reachable from the main branch.
    pub commit: String,
    /// When the watcher first saw it reachable.
    pub ts: f64,
}

/// Emitted by git::GitWatcher::poll when anything changed. See docs/SPEC.md §4.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GitObservation {
    pub ts: f64,
    /// Absolute repo root (main worktree path).
    pub repo: String,
    pub main_branch: String,
    pub main_head: String,
    /// All current worktrees, including the main one.
    pub worktrees: Vec<WorktreeInfo>,
    /// Branches newly detected as merged since the previous observation.
    pub merged: Vec<MergedBranch>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum Input {
    Raw(RawEvent),
    Git(GitObservation),
}

impl Input {
    pub fn ts(&self) -> f64 {
        match self {
            Input::Raw(e) => e.ts,
            Input::Git(g) => g.ts,
        }
    }
}

/// $AGENT_TREE_LOG, else ~/.claude/agent-tree/events.jsonl
pub fn default_log_path() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_TREE_LOG") {
        return PathBuf::from(p);
    }
    home_dir().join(".claude/agent-tree/events.jsonl")
}

/// $HOME, or %USERPROFILE% on Windows, else the current directory.
pub fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

pub fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
