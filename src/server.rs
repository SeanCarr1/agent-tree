//! `agent-tree serve`. Ticket T5. See SPEC.md §6.
use crate::sim::SimConfig;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct ServeOpts {
    pub port: u16,
    pub log_path: PathBuf,
    /// Serve viewer files from disk instead of the embedded copy (dev).
    pub viewer_dir: Option<PathBuf>,
    /// Feed a simulated session instead of (in addition to) the log.
    pub demo: Option<SimConfig>,
    /// Sim/replay time multiplier.
    pub speed: f64,
    /// Replay this events.jsonl from the start, paced by `speed`, instead of tailing.
    pub replay: Option<PathBuf>,
    pub open: bool,
}

pub async fn serve(_opts: ServeOpts) -> anyhow::Result<()> {
    todo!("T5")
}
