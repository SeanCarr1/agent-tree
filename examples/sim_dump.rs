//! Prints `generate(default)` as JSONL, one `Input` per line.
use agent_tree::sim::{SimConfig, generate};

fn main() {
    for i in generate(&SimConfig::default(), 1_700_000_000.0) {
        println!("{}", serde_json::to_string(&i).unwrap());
    }
}
