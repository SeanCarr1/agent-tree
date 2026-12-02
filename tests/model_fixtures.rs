mod model_common;
use agent_tree::event::Input;
use agent_tree::model::Model;
use agent_tree::protocol::*;
use model_common::*;
use serde_json::json;

const FIXTURES: &[&str] = &[
    "main_only",
    "subagents",
    "nested",
    "worktrees",
    "merge",
    "conflict",
    "conflict_open",
    "tests",
    "groups",
    "out_of_order",
];

#[test]
fn fold_of_deltas_equals_snapshot_for_every_fixture() {
    for name in FIXTURES {
        let inputs = load(name);
        for every in [1, 2, 3, 7, 1000] {
            let (f, m, sid) = fold(&inputs, every);
            let snap = m.snapshot(&sid).unwrap();
            assert_eq!(f.snap, snap, "fixture {name}, delta every {every}");
        }
    }
}

#[test]
fn fold_holds_when_git_observation_arrives_last() {
    let mut inputs = load("worktrees");
    let g = inputs.remove(1);
    assert!(matches!(g, Input::Git(_)));
    inputs.push(g);
    let (f, m, sid) = fold(&inputs, 3);
    assert_eq!(f.snap, m.snapshot(&sid).unwrap());
    let s = f.snap;
    assert_eq!(thread(&s, "T1").worktree.as_deref(), Some("impl-1"));
    assert_eq!(s.worktrees[0].thread.as_deref(), Some("T1"));
}

#[test]
fn main_only_session() {
    let s = snap_of("main_only");
    let info = s.session.clone().unwrap();
    assert_eq!(info.id, "s1");
    assert_eq!(info.title.as_deref(), Some("Fix the flaky login test"));
    assert_eq!(info.cwd.as_deref(), Some(REPO));
    assert_eq!(info.repo, None);
    assert_eq!((info.started, info.last), (T0, T0 + 14.0));
    assert!(info.live);
    assert_eq!(s.now, T0 + 14.0);
    assert_eq!(s.threads.len(), 1);
    let t = &s.threads[0];
    assert_eq!(
        (t.id.as_str(), t.label.as_str(), t.parent.clone()),
        ("T0", "main", None)
    );
    assert_eq!((t.start, t.end), (T0, None));
    assert_eq!(t.state, ThreadState::Done, "Stop event ends the turn");
    assert!(s.forks.is_empty() && s.groups.is_empty() && s.files.is_empty() && s.merges.is_empty());

    let kinds: Vec<(&str, SliceKind, &str)> = s
        .slices
        .iter()
        .map(|x| (x.id.as_str(), x.kind, x.label.as_str()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("r1", SliceKind::Read, "Read login.ts"),
            ("g1", SliceKind::Search, "Grep flaky"),
            ("g2", SliceKind::Search, "Glob"),
            ("e1", SliceKind::Edit, "Edit login.ts"),
            (
                "b1",
                SliceKind::Bash,
                "Bash ls -la /work/repo/src/some/very/long/dir"
            ),
            ("w1", SliceKind::Web, "WebFetch"),
            ("o1", SliceKind::Other, "TodoWrite"),
            ("b2", SliceKind::Bash, "Bash false"),
        ]
    );
    let e1 = slice(&s, "e1");
    assert_eq!(
        (e1.start, e1.end, e1.ok),
        (T0 + 6.0, Some(T0 + 8.0), Some(true))
    );
    assert_eq!(e1.thread, "T0");
    assert_eq!(e1.tool, "Edit");
    assert_eq!(
        e1.detail,
        Some(
            json!({"input": {"file_path": "/work/repo/src/login.ts"}, "resp": {"filePath": "/work/repo/src/login.ts"}})
        )
    );
    assert_eq!(slice(&s, "b2").ok, Some(false));
    assert!(s.slices.iter().all(|x| x.end.is_some()));
}

#[test]
fn subagents_heuristic_then_definitive_parent_and_label() {
    let inputs = load("subagents");
    // Before the Agent responses arrive, linking is heuristic: most recent unclaimed Agent slice.
    let s = snap(&before(&inputs, 22.0));
    assert_eq!(thread(&s, "T1").label, "impl three");
    assert_eq!(
        thread(&s, "T2").label,
        "impl two",
        "heuristic guess is wrong here"
    );
    assert_eq!(thread(&s, "T3").label, "impl one");
    assert!(
        s.threads
            .iter()
            .skip(1)
            .all(|t| t.parent.as_deref() == Some("T0"))
    );
    assert_eq!(
        thread(&s, "T0").state,
        ThreadState::Running,
        "open Agent slices"
    );

    // resp.agentId is definitive.
    let s = snap(&inputs);
    let t: Vec<_> = s
        .threads
        .iter()
        .map(|t| {
            (
                t.id.as_str(),
                t.label.as_str(),
                t.agent_id.as_deref().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        t,
        vec![
            ("T0", "main", ""),
            ("T1", "impl three", "x-c"),
            ("T2", "impl one", "x-a"),
            ("T3", "impl two", "x-b")
        ]
    );
    for id in ["T1", "T2", "T3"] {
        let th = thread(&s, id);
        assert_eq!(th.parent.as_deref(), Some("T0"));
        assert_eq!(th.agent_type.as_deref(), Some("general-purpose"));
        assert_eq!(th.state, ThreadState::Done);
        assert_eq!(th.group.as_deref(), Some("G1"));
    }
    let forks: Vec<_> = s
        .forks
        .iter()
        .map(|f| {
            (
                f.id.as_str(),
                f.parent.as_str(),
                f.child.as_str(),
                f.t - T0,
                f.join_t.map(|j| j - T0),
            )
        })
        .collect();
    assert_eq!(
        forks,
        vec![
            ("FT1", "T0", "T1", 4.0, Some(20.0)),
            ("FT2", "T0", "T2", 5.0, Some(21.0)),
            ("FT3", "T0", "T3", 6.0, Some(22.0)),
        ]
    );
    assert_eq!(thread(&s, "T1").end, Some(T0 + 20.0));
    assert_eq!(slice(&s, "cr0").thread, "T2");
    assert_eq!(thread(&s, "T0").state, ThreadState::Done);
    assert_eq!(s.groups.len(), 1);
}

#[test]
fn nested_subagent_and_reparent() {
    let inputs = load("nested");
    let s = snap(&before(&inputs, 9.0));
    assert_eq!(thread(&s, "T1").parent.as_deref(), Some("T0"));
    let t2 = thread(&s, "T2");
    assert_eq!(
        t2.parent.as_deref(),
        Some("T1"),
        "heuristic: most recent open Explore call is on T1"
    );
    assert_eq!(t2.label, "scan-y");
    assert_eq!(
        thread(&s, "T1").state,
        ThreadState::Running,
        "open Agent slice"
    );

    let s = snap(&inputs);
    let t2 = thread(&s, "T2");
    assert_eq!(
        t2.parent.as_deref(),
        Some("T0"),
        "definitive link re-parents"
    );
    assert_eq!(t2.label, "scan-x");
    assert_eq!(
        s.forks.iter().find(|f| f.child == "T2").unwrap().parent,
        "T0"
    );
    assert_eq!(thread(&s, "T1").parent.as_deref(), Some("T0"));
    assert_eq!(slice(&s, "nr1").thread, "T2");

    // Nested spawn proper: N3 (on T1) claims n-in when no better evidence exists.
    let s = snap(&before(&inputs, 11.0));
    assert_eq!(thread(&s, "T2").parent.as_deref(), Some("T1"));
    assert_eq!(thread(&s, "T2").label, "scan-y");
}

#[test]
fn worktree_binding_cwd_and_cd() {
    let s = snap_of("worktrees");
    let t1 = thread(&s, "T1");
    assert_eq!(
        (t1.worktree.as_deref(), t1.branch.as_deref()),
        (Some("impl-1"), Some("worktree-impl-1"))
    );
    // T2's cwd is the main repo but it ran `cd /work/other-wt && ls`.
    let t2 = thread(&s, "T2");
    assert_eq!(
        (t2.worktree.as_deref(), t2.branch.as_deref()),
        (Some("other-wt"), Some("feature-two"))
    );
    assert_eq!(thread(&s, "T0").worktree, None);
    assert_eq!(s.worktrees.len(), 2);
    let w1 = &s.worktrees[0];
    assert_eq!(w1.id, "wt:impl-1");
    assert_eq!(
        (w1.thread.as_deref(), w1.created - T0, w1.removed),
        (Some("T1"), 0.5, None)
    );
    assert_eq!(w1.branch.as_deref(), Some("worktree-impl-1"));
    let w2 = &s.worktrees[1];
    assert_eq!(
        (w2.id.as_str(), w2.thread.as_deref(), w2.removed),
        ("wt:other-wt", Some("T2"), Some(T0 + 20.0))
    );
    assert_eq!(s.session.unwrap().repo.as_deref(), Some(REPO));
}

#[test]
fn worktree_pattern_without_git_observation() {
    let mut e = raw(1.0, "PreToolUse", "p");
    e.cwd = Some("/r/.claude/worktrees/foo/sub".into());
    e.tool = Some("Read".into());
    e.tuid = Some("x".into());
    let s = snap(&[Input::Raw(e)]);
    let t = thread(&s, "T0");
    assert_eq!(
        (t.worktree.as_deref(), t.branch.as_deref()),
        (Some("foo"), Some("worktree-foo"))
    );
    assert!(s.worktrees.is_empty());
}

#[test]
fn merge_queue_rebase_merged() {
    let inputs = load("merge");
    let s = snap(&before(&inputs, 10.5));
    assert_eq!(merge(&s, "worktree-impl-1").queued_t, Some(T0 + 10.0));
    assert_eq!(merge(&s, "worktree-impl-1").merged_t, None);

    let s = snap(&inputs);
    assert_eq!(s.merges.len(), 1);
    let m = &s.merges[0];
    assert_eq!(
        (
            m.id.as_str(),
            m.thread.as_deref(),
            m.queued_t,
            m.rebase_t,
            m.merged_t,
            m.conflict
        ),
        (
            "merge:worktree-impl-1",
            Some("T1"),
            Some(T0 + 10.0),
            Some(T0 + 12.0),
            Some(T0 + 16.0),
            false
        )
    );
    let w = &s.worktrees[0];
    assert_eq!((w.created, w.removed), (T0 + 1.5, Some(T0 + 30.0)));
    assert!(s.files.is_empty(), "single holder is not contention");
    let t0 = thread(&s, "T0");
    assert_eq!((t0.end, t0.state), (Some(T0 + 31.0), ThreadState::Done));
    assert_eq!(thread(&s, "T1").state, ThreadState::Done);
}

#[test]
fn conflict_blocks_thread_until_merged() {
    let s = snap_of("conflict_open");
    assert_eq!(s.files.len(), 1, "only the contended file is emitted");
    let f = &s.files[0];
    assert_eq!(
        (f.id.as_str(), f.path.as_str(), f.conflict),
        ("file:src/api/client.ts", "src/api/client.ts", true)
    );
    let h: Vec<_> = f
        .holders
        .iter()
        .map(|h| (h.thread.as_str(), h.from - T0, h.to.map(|t| t - T0)))
        .collect();
    assert_eq!(h, vec![("T1", 3.0, Some(13.0)), ("T2", 5.0, None)]);
    let m7 = merge(&s, "worktree-impl-7");
    assert!(m7.conflict);
    assert_eq!(
        (m7.queued_t, m7.merged_t, m7.rebase_t),
        (Some(T0 + 11.0), None, None)
    );
    let m4 = merge(&s, "worktree-impl-4");
    assert!(!m4.conflict);
    assert_eq!(
        (m4.queued_t, m4.merged_t),
        (Some(T0 + 10.0), Some(T0 + 13.0))
    );
    assert_eq!(thread(&s, "T2").label, "impl-7");
    assert_eq!(thread(&s, "T2").state, ThreadState::Blocked);
    assert_eq!(thread(&s, "T1").state, ThreadState::Done, "T1 is merged");
    assert_eq!(thread(&s, "T0").state, ThreadState::Running);
    assert!(slice(&s, "cb7").ok == Some(false));
}

#[test]
fn conflict_resolved_by_rebase_and_merge() {
    let s = snap_of("conflict");
    let m7 = merge(&s, "worktree-impl-7");
    assert_eq!(
        (m7.queued_t, m7.rebase_t, m7.merged_t, m7.conflict),
        (Some(T0 + 11.0), Some(T0 + 20.0), Some(T0 + 26.0), true)
    );
    assert_eq!(thread(&s, "T2").state, ThreadState::Done);
    let f = &s.files[0];
    assert_eq!(f.holders[1].to, Some(T0 + 26.0));
    assert!(f.conflict);
    assert_eq!(s.files.len(), 1);
    assert_eq!(
        s.worktrees.iter().filter(|w| w.removed.is_none()).count(),
        1
    );
}

#[test]
fn test_runs() {
    let s = snap_of("tests");
    let t: Vec<_> = s
        .tests
        .iter()
        .map(|t| (t.id.as_str(), t.ok, t.summary.as_str(), t.end.is_some()))
        .collect();
    assert_eq!(
        t,
        vec![
            ("test:t1", Some(false), "41 passed, 2 failed", true),
            ("test:t2", Some(true), "43 passed, 0 failed", true),
            ("test:t3", Some(true), "pytest -x tests/", true),
            ("test:t4", Some(true), "7 passed", true),
            ("test:t6", None, "yarn test", false),
        ]
    );
    assert_eq!(s.tests[0].t, T0 + 1.0);
    assert_eq!(s.tests[0].end, Some(T0 + 4.0));
    assert_eq!(s.tests[0].thread, "T0");
    assert_eq!(slice(&s, "t1").kind, SliceKind::Test);
    assert_eq!(
        slice(&s, "t5").kind,
        SliceKind::Bash,
        "'tests.txt' is not a test run"
    );
    assert_eq!(slice(&s, "t6").end, None);
    // A long command is truncated to 60 chars when there is no summary in the output.
    assert_eq!(slice(&s, "t4").kind, SliceKind::Test);
}

#[test]
fn groups_form_at_three_and_late_sibling_joins() {
    let inputs = load("groups");
    let s = snap(&before(&inputs, 6.0));
    assert!(s.groups.is_empty(), "two siblings are not a group");
    let s = snap(&before(&inputs, 9.0));
    assert_eq!(s.groups.len(), 1);
    assert_eq!(s.groups[0].label, "general-purpose ×3");
    let s = snap(&inputs);
    assert_eq!(s.groups.len(), 1);
    let g = &s.groups[0];
    assert_eq!(
        (g.id.as_str(), g.parent.as_str(), g.label.as_str()),
        ("G1", "T0", "general-purpose ×4")
    );
    assert_eq!(g.members, vec!["T1", "T2", "T3", "T4"]);
    for id in ["T1", "T2", "T3", "T4"] {
        assert_eq!(thread(&s, id).group.as_deref(), Some("G1"));
    }
    assert_eq!(thread(&s, "T5").group, None, "43 s later");
    assert_eq!(thread(&s, "T6").group, None, "only two Explore siblings");
    assert_eq!(thread(&s, "T7").group, None);
}

#[test]
fn out_of_order_and_unknown_aid() {
    let inputs = load("out_of_order");
    // Unknown aid before SubagentStart creates the thread lazily.
    let s = snap(&inputs[..5]);
    assert_eq!(s.threads.len(), 2);
    let t1 = thread(&s, "T1");
    assert_eq!(
        (
            t1.agent_id.as_deref(),
            t1.agent_type.as_deref(),
            t1.parent.as_deref()
        ),
        (Some("late-1"), Some("Explore"), Some("T0"))
    );
    assert_eq!(t1.start, T0 + 12.0);
    assert_eq!(slice(&s, "o3").thread, "T1");
    assert_eq!(slice(&s, "o3").end, None);
    assert_eq!(t1.state, ThreadState::Running);

    let s = snap(&inputs);
    let t1 = thread(&s, "T1");
    assert_eq!(
        (t1.start, t1.end, t1.state, t1.label.as_str()),
        (T0 + 11.5, Some(T0 + 14.0), ThreadState::Done, "Explore")
    );
    assert_eq!(s.forks[0].t, T0 + 11.5);
    assert_eq!(s.forks[0].join_t, Some(T0 + 14.0));
    // Post before Pre: Pre gives the start, Post the end.
    let o1 = slice(&s, "o1");
    assert_eq!(
        (o1.start, o1.end, o1.ok),
        (T0 + 3.0, Some(T0 + 5.0), Some(true))
    );
    assert_eq!(s.slices.iter().filter(|x| x.id == "o1").count(), 1);
    // Post only: start = ts - dur.
    let o2 = slice(&s, "o2");
    assert_eq!(
        (o2.start, o2.end, o2.kind),
        (T0 + 8.5, Some(T0 + 10.0), SliceKind::Search)
    );
    // No tuid: id is "<sid>:<seq>" and the Post pairs with the open Bash on the thread.
    let b = slice(&s, "s1:1");
    assert_eq!(
        (b.start, b.end, b.ok),
        (T0 + 15.0, Some(T0 + 16.0), Some(true))
    );
    assert_eq!(s.slices.len(), 5);
}

#[test]
fn joining_failed_and_idle_states() {
    let mut v: Vec<Input> = vec![];
    fn push(v: &mut Vec<Input>, ts: f64, ev: &str, f: &dyn Fn(&mut agent_tree::event::RawEvent)) {
        let mut e = raw(ts, ev, "j");
        f(&mut e);
        v.push(Input::Raw(e));
    }
    push(&mut v, 0.0, "UserPromptSubmit", &|_| {});
    push(&mut v, 1.0, "PreToolUse", &|e| {
        e.tool = Some("Agent".into());
        e.tuid = Some("a".into());
        e.input = Some(json!({"description": "d", "subagent_type": "Explore"}));
    });
    push(&mut v, 2.0, "SubagentStart", &|e| {
        e.aid = Some("c".into());
        e.atype = Some("Explore".into());
    });
    push(&mut v, 3.0, "PostToolUse", &|e| {
        e.tool = Some("Agent".into());
        e.tuid = Some("a".into());
        e.resp = Some(json!({"status": "async_launched"}));
    });
    let s = snap(&v);
    assert_eq!(thread(&s, "T1").parent.as_deref(), Some("T0"));
    assert_eq!(
        thread(&s, "T0").state,
        ThreadState::Joining,
        "no open slice, child still running"
    );
    push(&mut v, 4.0, "PostToolUse", &|e| {
        e.aid = Some("c".into());
        e.atype = Some("Explore".into());
        e.tool = Some("Bash".into());
        e.tuid = Some("z".into());
        e.ok = Some(false);
        e.dur_ms = Some(500.0);
    });
    push(&mut v, 5.0, "SubagentStop", &|e| e.aid = Some("c".into()));
    let s = snap(&v);
    assert_eq!(
        thread(&s, "T1").state,
        ThreadState::Failed,
        "last call failed, then stopped"
    );
    assert_eq!(
        thread(&s, "T0").state,
        ThreadState::Running,
        "child done, T0 idle but alive"
    );
}

#[test]
fn sessions_sorting_and_live() {
    let mut m = Model::new();
    let mut e = raw(0.0, "UserPromptSubmit", "old");
    e.cwd = Some("/a".into());
    e.extra = Some(json!({"prompt": "x".repeat(200)}));
    m.ingest(&Input::Raw(e));
    m.ingest(&Input::Raw(raw(5.0, "Stop", "mid")));
    m.ingest(&Input::Raw(raw(100.0, "Stop", "new")));
    let l = m.sessions();
    assert_eq!(
        l.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        vec!["new", "mid", "old"]
    );
    assert!(l.iter().all(|s| s.live));
    assert_eq!(l[2].title.as_ref().unwrap().chars().count(), 120);
    m.ingest(&Input::Raw(raw(700.0, "SessionEnd", "new")));
    let l = m.sessions();
    assert!(
        !l.iter().find(|s| s.id == "old").unwrap().live,
        "> 10 min old"
    );
    assert!(
        !l.iter().find(|s| s.id == "new").unwrap().live,
        "SessionEnd"
    );
    assert!(m.snapshot("nope").is_none());
    assert!(m.take_delta("nope").is_none());
}

#[test]
fn take_delta_semantics() {
    let inputs = load("main_only");
    let mut m = Model::new();
    for i in &inputs[..4] {
        m.ingest(i);
    }
    let d1 = m.take_delta("s1").unwrap();
    assert_eq!(d1.seq, 1);
    assert_eq!(d1.now, T0 + 2.0);
    assert!(d1.session.is_some());
    assert_eq!(d1.threads.len(), 1);
    assert_eq!(d1.slices.len(), 1);
    assert!(m.take_delta("s1").is_none(), "nothing changed");
    m.ingest(&inputs[4]);
    let d2 = m.take_delta("s1").unwrap();
    assert_eq!(d2.seq, 2);
    assert_eq!(
        d2.slices.len(),
        1,
        "only the changed slice, with its full value"
    );
    assert_eq!(d2.slices[0].id, "r1");
    assert_eq!(d2.slices[0].end, Some(T0 + 3.0));
    assert!(d2.threads.is_empty());
}
