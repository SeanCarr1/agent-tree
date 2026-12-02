//! `agent-tree install|uninstall`. Ticket T1. See SPEC.md §2.4.
use std::path::Path;

/// Add the hook entries to a Claude Code settings.json. Idempotent. Returns a human summary.
pub fn install(_settings: &Path, _binary: &Path, _dry_run: bool) -> anyhow::Result<String> {
    todo!("T1")
}

pub fn uninstall(_settings: &Path, _dry_run: bool) -> anyhow::Result<String> {
    todo!("T1")
}
