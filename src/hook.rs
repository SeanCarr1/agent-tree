//! `agent-tree hook`. Ticket T1. See SPEC.md §2.
use crate::event::RawEvent;
use serde_json::Value;
use std::io::Read;
use std::path::Path;

/// Turn a Claude Code hook payload into a compact RawEvent.
pub fn compact(_payload: &Value, _ts: f64) -> Option<RawEvent> {
    todo!("T1")
}

/// Read one payload from `stdin` and append it to `log_path`. Callers ignore the error and exit 0.
pub fn run_hook(_log_path: &Path, _stdin: impl Read) -> anyhow::Result<()> {
    todo!("T1")
}
