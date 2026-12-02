//! Event-folding state model. Ticket T2. See SPEC.md §3.
use crate::event::Input;
use crate::protocol::{Delta, SessionInfo, Snapshot};

#[derive(Default)]
pub struct Model {}

impl Model {
    pub fn new() -> Self {
        Self::default()
    }
    /// Fold one input. Inputs arrive roughly but not strictly in ts order.
    pub fn ingest(&mut self, _input: &Input) {
        todo!("T2")
    }
    pub fn sessions(&self) -> Vec<SessionInfo> {
        todo!("T2")
    }
    pub fn snapshot(&self, _sid: &str) -> Option<Snapshot> {
        todo!("T2")
    }
    /// Entities of this session changed since the previous call (or since creation).
    pub fn take_delta(&mut self, _sid: &str) -> Option<Delta> {
        todo!("T2")
    }
}
