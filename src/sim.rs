//! Synthetic swarm sessions. Ticket T4. See SPEC.md §5.
use crate::event::Input;

#[derive(Clone, Debug)]
pub struct SimConfig {
    pub implementers: usize,
    pub reviewers: usize,
    pub nested_subagent: bool,
    pub conflict: bool,
    pub failing_test: bool,
    pub seed: u64,
    pub session_id: String,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self { implementers: 9, reviewers: 3, nested_subagent: true, conflict: true, failing_test: true, seed: 7, session_id: "sim-0001".into() }
    }
}

/// All inputs of one simulated session starting at `t0`, sorted by ts.
pub fn generate(_cfg: &SimConfig, _t0: f64) -> Vec<Input> {
    todo!("T4")
}
