use agent_tree::event::{Input, RawEvent};
use agent_tree::sim::{SimConfig, generate};
use std::collections::{HashMap, HashSet};

const T0: f64 = 1_700_000_000.0;

fn raws(v: &[Input]) -> Vec<&RawEvent> {
    v.iter()
        .filter_map(|i| if let Input::Raw(e) = i { Some(e) } else { None })
        .collect()
}

fn text(e: &RawEvent) -> String {
    serde_json::to_string(e).unwrap()
}

#[test]
fn ts_non_decreasing_and_bookends() {
    let v = generate(&SimConfig::default(), T0);
    assert!(v.windows(2).all(|w| w[0].ts() <= w[1].ts()));
    let r = raws(&v);
    assert_eq!(r.first().unwrap().ev, "UserPromptSubmit");
    assert_eq!(r.last().unwrap().ev, "Stop");
    assert!(v[0].ts() >= T0);
    let span = v.last().unwrap().ts() - T0;
    assert!((300.0..1800.0).contains(&span), "span {span}");
}

#[test]
fn pre_post_pairs_match() {
    for cfg in [
        SimConfig::default(),
        SimConfig {
            implementers: 3,
            conflict: false,
            nested_subagent: false,
            failing_test: false,
            ..Default::default()
        },
    ] {
        let v = generate(&cfg, T0);
        let mut open: HashMap<&str, &RawEvent> = HashMap::new();
        let mut seen = HashSet::new();
        for e in raws(&v) {
            match e.ev.as_str() {
                "PreToolUse" => {
                    let id = e.tuid.as_deref().unwrap();
                    assert!(seen.insert(id), "dup tuid {id}");
                    open.insert(id, e);
                }
                "PostToolUse" => {
                    let pre = open
                        .remove(e.tuid.as_deref().unwrap())
                        .expect("post without pre");
                    assert_eq!(pre.tool, e.tool);
                    assert_eq!(pre.aid, e.aid);
                    assert!(e.ts >= pre.ts);
                    assert!(e.ok.is_some() && e.resp.is_some());
                }
                _ => {}
            }
        }
        assert!(open.is_empty(), "unclosed: {}", open.len());
    }
}

#[test]
fn implementer_count_matches() {
    for n in [0, 1, 5, 9, 12] {
        let cfg = SimConfig {
            implementers: n,
            ..Default::default()
        };
        let v = generate(&cfg, T0);
        let impls = raws(&v)
            .iter()
            .filter(|e| e.ev == "PreToolUse" && e.tool.as_deref() == Some("Agent"))
            .filter(|e| {
                e.input.as_ref().unwrap()["description"]
                    .as_str()
                    .unwrap()
                    .starts_with("impl-")
            })
            .count();
        assert_eq!(impls, n);
        let reviewers = raws(&v)
            .iter()
            .filter(|e| e.ev == "SubagentStart" && e.atype.as_deref() == Some("Explore"))
            .count();
        assert_eq!(reviewers, cfg.reviewers);
    }
}

#[test]
fn serde_round_trips() {
    for i in generate(&SimConfig::default(), T0) {
        let s = serde_json::to_string(&i).unwrap();
        let back: Input = serde_json::from_str(&s).unwrap();
        assert_eq!(i, back);
    }
}

#[test]
fn deterministic_per_seed() {
    let a = generate(&SimConfig::default(), T0);
    let b = generate(&SimConfig::default(), T0);
    assert_eq!(a, b);
    let c = generate(
        &SimConfig {
            seed: 8,
            ..Default::default()
        },
        T0,
    );
    assert_ne!(a, c);
}

#[test]
fn scales_to_40_implementers() {
    let cfg = SimConfig {
        implementers: 40,
        ..Default::default()
    };
    let start = std::time::Instant::now();
    let v = generate(&cfg, T0);
    let el = start.elapsed();
    assert!(v.len() > 2500);
    assert!(el.as_millis() < 50, "took {el:?}");
}

#[test]
fn agent_shapes_and_children() {
    let v = generate(&SimConfig::default(), T0);
    let r = raws(&v);
    let mut ids = HashSet::new();
    for e in &r {
        if e.ev == "PostToolUse" && e.tool.as_deref() == Some("Agent") {
            let resp = e.resp.as_ref().unwrap();
            assert!(
                resp["agentId"].is_string()
                    && resp["status"].is_string()
                    && resp["totalTokens"].is_number()
            );
            assert!(ids.insert(resp["agentId"].as_str().unwrap().to_string()));
        }
        if e.ev == "PreToolUse" && e.tool.as_deref() == Some("Agent") {
            assert!(e.input.as_ref().unwrap().get("subagent_type").is_some());
        }
    }
    let starts: Vec<_> = r.iter().filter(|e| e.ev == "SubagentStart").collect();
    let stops = r.iter().filter(|e| e.ev == "SubagentStop").count();
    assert_eq!(starts.len(), 9 + 1 + 3 + 1); // impl + tests + reviewers + fixer
    assert_eq!(stops, starts.len());
    for s in starts {
        assert!(ids.contains(s.aid.as_deref().unwrap()));
    }
    // Implementers work in their own worktree on edits.
    let edit = r
        .iter()
        .find(|e| e.tool.as_deref() == Some("Edit") && e.aid.is_some())
        .unwrap();
    assert!(
        edit.cwd
            .as_deref()
            .unwrap()
            .contains("/.claude/worktrees/impl-")
    );
    assert!(
        edit.input.as_ref().unwrap()["file_path"]
            .as_str()
            .unwrap()
            .starts_with(edit.cwd.as_deref().unwrap())
    );
}

#[test]
fn nested_subagent_toggle() {
    let on = generate(&SimConfig::default(), T0);
    let off = generate(
        &SimConfig {
            nested_subagent: false,
            ..Default::default()
        },
        T0,
    );
    let has = |v: &[Input]| {
        raws(v)
            .iter()
            .any(|e| e.atype.as_deref() == Some("test-runner"))
    };
    assert!(has(&on));
    assert!(!has(&off));
}

#[test]
fn conflict_scenario() {
    let v = generate(&SimConfig::default(), T0);
    let r = raws(&v);
    let conflict: Vec<_> = r
        .iter()
        .filter(|e| text(e).contains("CONFLICT (content): Merge conflict in src/api/client.ts"))
        .collect();
    assert_eq!(conflict.len(), 1);
    assert_eq!(conflict[0].aid, None);
    assert_eq!(conflict[0].ok, Some(false));
    assert!(
        conflict[0].input.as_ref().unwrap()["command"]
            .as_str()
            .unwrap()
            .contains("git merge worktree-impl-7")
    );
    let client_edits: HashSet<_> = r
        .iter()
        .filter(|e| e.tool.as_deref() == Some("Edit") && e.ev == "PreToolUse")
        .filter(|e| {
            e.input.as_ref().unwrap()["file_path"]
                .as_str()
                .unwrap()
                .ends_with("src/api/client.ts")
        })
        .map(|e| e.cwd.clone().unwrap())
        .collect();
    assert_eq!(client_edits.len(), 2);
    let rebase = r
        .iter()
        .find(|e| {
            e.ev == "PreToolUse"
                && e.input
                    .as_ref()
                    .is_some_and(|i| i["command"] == "git rebase main")
        })
        .unwrap();
    assert!(rebase.cwd.as_deref().unwrap().ends_with("impl-7"));
    assert!(rebase.ts > conflict[0].ts);
    let off = generate(
        &SimConfig {
            conflict: false,
            ..Default::default()
        },
        T0,
    );
    assert!(!raws(&off).iter().any(|e| text(e).contains("CONFLICT")));
}

#[test]
fn failing_test_and_fixer() {
    let v = generate(&SimConfig::default(), T0);
    let r = raws(&v);
    let fail = r
        .iter()
        .find(|e| e.ev == "PostToolUse" && text(e).contains("41 passed, 2 failed"))
        .unwrap();
    assert_eq!(fail.ok, Some(false));
    assert_eq!(fail.aid, None);
    let fix = r
        .iter()
        .find(|e| e.ev == "PostToolUse" && text(e).contains("43 passed"))
        .unwrap();
    assert_eq!(fix.ok, Some(true));
    assert!(fix.cwd.as_deref().unwrap().ends_with("worktrees/fix-e2e"));
    assert!(fix.ts > fail.ts);
    let off = generate(
        &SimConfig {
            failing_test: false,
            ..Default::default()
        },
        T0,
    );
    assert!(!raws(&off).iter().any(|e| text(e).contains("2 failed")));
}

#[test]
fn git_observations() {
    let cfg = SimConfig::default();
    let v = generate(&cfg, T0);
    let git: Vec<_> = v
        .iter()
        .filter_map(|i| if let Input::Git(g) = i { Some(g) } else { None })
        .collect();
    let merged: Vec<_> = git
        .iter()
        .flat_map(|g| g.merged.iter().map(|m| (m.branch.clone(), g.ts)))
        .collect();
    assert_eq!(merged.len(), 9 + 1);
    let names: HashSet<_> = merged.iter().map(|m| m.0.clone()).collect();
    assert_eq!(names.len(), merged.len(), "each merge reported once");
    assert!(names.contains("worktree-fix-e2e"));
    let m4 = merged.iter().find(|m| m.0 == "worktree-impl-4").unwrap().1;
    let m7 = merged.iter().find(|m| m.0 == "worktree-impl-7").unwrap().1;
    assert!(m4 < m7);
    for g in &git {
        assert_eq!(g.repo, "/home/dev/acme");
        assert_eq!(g.worktrees.iter().filter(|w| w.is_main).count(), 1);
        assert!(g.worktrees[0].is_main);
    }
    assert!(git.iter().any(|g| g.worktrees.len() == 1 + 9));
    assert_eq!(
        git.last().unwrap().worktrees.len(),
        1,
        "all worktrees removed"
    );
    // Worktree appears before the child's first event.
    let first_child = raws(&v)
        .into_iter()
        .find(|e| {
            e.cwd
                .as_deref()
                .is_some_and(|c| c.ends_with("worktrees/impl-1"))
        })
        .unwrap();
    let added = git
        .iter()
        .find(|g| {
            g.worktrees
                .iter()
                .any(|w| w.path.ends_with("worktrees/impl-1"))
        })
        .unwrap();
    assert!(added.ts <= first_child.ts);
}
