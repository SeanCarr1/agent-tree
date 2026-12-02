mod model_common;
use agent_tree::event::Input;
use agent_tree::model::{Clock, Model};
use model_common::{T0, raw};

fn live(m: &Model, sid: &str) -> bool {
    m.sessions().iter().find(|s| s.id == sid).unwrap().live
}

#[test]
fn wall_clock_ends_idle_sessions() {
    let mut m = Model::new();
    m.ingest(&Input::Raw(raw(0.0, "UserPromptSubmit", "a")));
    m.set_clock(Some(Clock {
        now: T0 + 60.0,
        paced: false,
    }));
    assert!(live(&m, "a"));
    // Nothing ingested since, but real time moved on: no longer live.
    m.set_clock(Some(Clock {
        now: T0 + 601.0,
        paced: false,
    }));
    assert!(!live(&m, "a"));
}

#[test]
fn paced_stop_then_silence_is_not_live() {
    let mut m = Model::new();
    m.ingest(&Input::Raw(raw(0.0, "UserPromptSubmit", "a")));
    m.ingest(&Input::Raw(raw(10.0, "Stop", "a")));
    m.set_clock(Some(Clock {
        now: T0 + 50.0,
        paced: true,
    }));
    assert!(live(&m, "a"), "40 s after Stop");
    m.set_clock(Some(Clock {
        now: T0 + 71.0,
        paced: true,
    }));
    assert!(!live(&m, "a"), "61 s after Stop");
    // Real (non-paced) sessions stay live after Stop until the 10 min window.
    m.set_clock(Some(Clock {
        now: T0 + 71.0,
        paced: false,
    }));
    assert!(live(&m, "a"));
    // A later event revives it.
    m.ingest(&Input::Raw(raw(72.0, "UserPromptSubmit", "a")));
    m.set_clock(Some(Clock {
        now: T0 + 80.0,
        paced: true,
    }));
    assert!(live(&m, "a"));
}
