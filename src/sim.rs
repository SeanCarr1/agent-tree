//! Synthetic swarm sessions. Ticket T4. See docs/SPEC.md §5.
use crate::event::{GitObservation, Input, MergedBranch, RawEvent, WorktreeInfo};
use serde_json::{Value, json};
use std::collections::HashMap;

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
        Self {
            implementers: 9,
            reviewers: 3,
            nested_subagent: true,
            conflict: true,
            failing_test: true,
            seed: 7,
            session_id: "sim-0001".into(),
        }
    }
}

const REPO: &str = "/home/dev/acme";
const PROMPT: &str = "Move auth to the new HTTP client across all packages";
const CLIENT_TS: &str = "src/api/client.ts";

/// splitmix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next() % (hi - lo + 1) as u64) as usize
    }
    fn between(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f()
    }
    /// Think time between tool calls, 0.5..20 s.
    fn gap(&mut self) -> f64 {
        let u = self.f();
        0.5 + 19.5 * u.powf(0.7)
    }
}

fn mix(n: u64) -> String {
    let mut r = Rng(n.wrapping_mul(0x1234_5678_9ABC_DEF1));
    format!("{:016x}{:016x}{:08x}", r.next(), r.next(), r.next() >> 32)
}

#[derive(Clone)]
struct Actor {
    aid: Option<String>,
    atype: Option<String>,
    cwd: String,
}

enum GitOp {
    Init,
    Add { path: String, branch: String },
    Commit { branch: String },
    Merge { branch: String },
    Remove { branch: String },
}

struct Child {
    k: usize,
    actor: Actor,
    tuid: String,
    input: Value,
    spawn_ts: f64,
    branch: String,
    work_end: f64,
}

struct B {
    out: Vec<Input>,
    rng: Rng,
    sid: String,
    tu: u64,
    ops: Vec<(f64, GitOp)>,
}

fn round_ms(t: f64) -> f64 {
    (t * 1000.0).round() / 1000.0
}

impl B {
    fn tuid(&mut self) -> String {
        self.tu += 1;
        format!("toolu_{:08}", self.tu)
    }

    fn aid(&mut self) -> String {
        format!("a{:016x}", self.rng.next() >> 8)
    }

    fn raw(&mut self, ts: f64, ev: &str, a: &Actor) -> RawEvent {
        RawEvent {
            ts: round_ms(ts),
            ev: ev.into(),
            sid: self.sid.clone(),
            aid: a.aid.clone(),
            atype: a.atype.clone(),
            cwd: Some(a.cwd.clone()),
            tool: None,
            tuid: None,
            input: None,
            resp: None,
            dur_ms: None,
            ok: None,
            extra: None,
        }
    }

    fn push(&mut self, e: RawEvent) {
        self.out.push(Input::Raw(e));
    }

    fn pre(&mut self, a: &Actor, t: f64, tool: &str, input: Value) -> String {
        let id = self.tuid();
        let mut e = self.raw(t, "PreToolUse", a);
        e.tool = Some(tool.into());
        e.tuid = Some(id.clone());
        e.input = Some(input);
        self.push(e);
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn post(
        &mut self,
        a: &Actor,
        t: f64,
        tool: &str,
        id: &str,
        input: Value,
        resp: Value,
        ok: bool,
        dur: f64,
    ) {
        let mut e = self.raw(t, "PostToolUse", a);
        e.tool = Some(tool.into());
        e.tuid = Some(id.into());
        e.input = Some(input);
        e.resp = Some(resp);
        e.ok = Some(ok);
        e.dur_ms = Some((dur * 1000.0).round());
        self.push(e);
    }

    /// A complete tool call; returns its end time.
    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        a: &Actor,
        t: f64,
        tool: &str,
        input: Value,
        resp: Value,
        ok: bool,
        dur: f64,
    ) -> f64 {
        let id = self.pre(a, t, tool, input.clone());
        self.post(a, t + dur, tool, &id, input, resp, ok, dur);
        t + dur
    }

    #[allow(clippy::too_many_arguments)]
    fn bash(
        &mut self,
        a: &Actor,
        t: f64,
        cmd: &str,
        desc: &str,
        out: &str,
        err: &str,
        code: i32,
        dur: f64,
    ) -> f64 {
        let mut resp = json!({"exit_code": code, "interrupted": false, "stdout_tail": out});
        if !err.is_empty() {
            resp["stderr_tail"] = json!(err);
        }
        self.call(
            a,
            t,
            "Bash",
            json!({"command": cmd, "description": desc}),
            resp,
            code == 0,
            dur,
        )
    }

    fn read(&mut self, a: &Actor, t: f64, path: &str) -> f64 {
        let d = self.rng.between(0.05, 0.4);
        self.call(
            a,
            t,
            "Read",
            json!({"file_path": path}),
            json!({"type": "text", "filePath": path}),
            true,
            d,
        )
    }

    fn grep(&mut self, a: &Actor, t: f64, pat: &str, path: &str) -> f64 {
        let d = self.rng.between(0.2, 1.0);
        let n = self.rng.range(1, 14);
        self.call(
            a,
            t,
            "Grep",
            json!({"pattern": pat, "path": path}),
            json!({"numFiles": n}),
            true,
            d,
        )
    }

    fn glob(&mut self, a: &Actor, t: f64, pat: &str) -> f64 {
        let d = self.rng.between(0.1, 0.6);
        let n = self.rng.range(2, 40);
        self.call(
            a,
            t,
            "Glob",
            json!({"pattern": pat}),
            json!({"numFiles": n}),
            true,
            d,
        )
    }

    fn edit(&mut self, a: &Actor, t: f64, path: &str) -> f64 {
        let d = self.rng.between(0.1, 0.5);
        let tool = if self.rng.f() < 0.12 { "Write" } else { "Edit" };
        let ty = if tool == "Write" { "create" } else { "update" };
        self.call(
            a,
            t,
            tool,
            json!({"file_path": path}),
            json!({"filePath": path, "type": ty}),
            true,
            d,
        )
    }

    fn npm_test(&mut self, a: &Actor, t: f64, scope: &str, out: &str, ok: bool) -> f64 {
        let d = self.rng.between(4.0, 15.0);
        let cmd = if scope.is_empty() {
            "npm test".to_string()
        } else {
            format!("npm test -- {scope}")
        };
        let (code, err) = if ok {
            (0, "")
        } else {
            (1, "npm ERR! Test failed. See above for more details.")
        };
        self.bash(a, t, &cmd, "Run the test suite", out, err, code, d)
    }

    fn sub_start(&mut self, a: &Actor, t: f64) {
        let e = self.raw(t, "SubagentStart", a);
        self.push(e);
    }

    fn sub_stop(&mut self, a: &Actor, t: f64, msg: &str) {
        let mut e = self.raw(t, "SubagentStop", a);
        let id = a.aid.clone().unwrap_or_default();
        e.extra = Some(json!({
            "agent_transcript_path": format!("/home/dev/.claude/projects/acme/{}/subagents/agent-{id}.jsonl", self.sid),
            "last_message": msg,
        }));
        self.push(e);
    }

    /// PostToolUse of the Agent call that spawned `child`, arriving when it stops.
    fn agent_post(
        &mut self,
        parent: &Actor,
        t: f64,
        tuid: &str,
        input: Value,
        aid: &str,
        start: f64,
    ) {
        let tokens = self.rng.range(18_000, 160_000);
        let resp = json!({"agentId": aid, "status": "completed", "totalTokens": tokens});
        self.post(parent, t, "Agent", tuid, input, resp, true, t - start);
    }

    fn git(&mut self, t: f64, op: GitOp) {
        self.ops.push((t, op));
    }

    /// One implementer (or the fixer when `fix`): returns after its last work call, before SubagentStop.
    #[allow(clippy::too_many_arguments)]
    fn child(
        &mut self,
        name: &str,
        k: usize,
        spawn_ts: f64,
        tuid: String,
        input: Value,
        cfg: &SimConfig,
        min_end: f64,
    ) -> Child {
        let wt = format!("{REPO}/.claude/worktrees/{name}");
        let branch = format!("worktree-{name}");
        let aid = self.aid();
        let actor = Actor {
            aid: Some(aid),
            atype: Some("general-purpose".into()),
            cwd: wt.clone(),
        };
        self.git(
            spawn_ts + 0.6,
            GitOp::Add {
                path: wt.clone(),
                branch: branch.clone(),
            },
        );
        self.sub_start(&actor, spawn_ts + 0.8);
        let pkg = format!("packages/svc-{k}");
        let files = [
            format!("{wt}/{pkg}/src/auth.ts"),
            format!("{wt}/{pkg}/src/http.ts"),
            format!("{wt}/{pkg}/src/session.ts"),
            format!("{wt}/{pkg}/src/index.ts"),
            format!("{wt}/{pkg}/test/auth.test.ts"),
            format!("{wt}/{pkg}/package.json"),
        ];
        let pats = [
            "axios",
            "legacyClient",
            "fetchJson\\(",
            "from '\\.\\./http'",
            "HttpClient",
            "Authorization",
        ];
        let client_conflict = cfg.conflict && (k == 4 || k == 7);
        let n = if k == 4 {
            self.rng.range(35, 55)
        } else {
            self.rng.range(15, 60)
        };
        let client_idx = if k == 7 { 3 } else { 5 };
        let nested_idx = n / 2;
        let mut t = spawn_ts + 0.8 + self.rng.between(0.8, 2.0);
        for i in 0..n {
            if i == n - 2 {
                t = t.max(min_end);
                let tests = self.rng.range(8, 30);
                let out = format!(
                    "PASS {pkg}/test/auth.test.ts\nTests:       {tests} passed, {tests} total\n"
                );
                t = self.npm_test(&actor, t, &pkg, &out, true) + 0.8;
            } else if i == n - 1 {
                let cmd = format!(
                    "git add -A && git commit -m \"{pkg}: migrate auth to new HTTP client\""
                );
                let out = format!(
                    "[{branch} {}] {pkg}: migrate auth to new HTTP client\n {} files changed, {} insertions(+), {} deletions(-)\n",
                    &mix(self.tu)[..7],
                    self.rng.range(2, 6),
                    self.rng.range(12, 90),
                    self.rng.range(5, 60)
                );
                t = self.bash(&actor, t, &cmd, "Commit changes", &out, "", 0, 0.6);
                self.git(
                    t + 1.2,
                    GitOp::Commit {
                        branch: branch.clone(),
                    },
                );
            } else if cfg.nested_subagent && k == 6 && i == nested_idx {
                t = self.nested(&actor, t, k) + self.rng.gap();
                continue;
            } else if client_conflict && i == client_idx {
                t = self.edit(&actor, t, &format!("{wt}/{CLIENT_TS}"));
            } else if i == 0 {
                t = self.read(&actor, t, &files[5]);
            } else if i == 1 {
                t = self.grep(&actor, t, pats[0], &format!("{wt}/{pkg}"));
            } else {
                let r = self.rng.f();
                let f = files[self.rng.range(0, 4)].clone();
                t = if r < 0.34 {
                    self.read(&actor, t, &f)
                } else if r < 0.5 {
                    let p = pats[self.rng.range(0, pats.len() - 1)];
                    self.grep(&actor, t, p, &format!("{wt}/{pkg}"))
                } else if r < 0.54 {
                    self.glob(&actor, t, &format!("{pkg}/**/*.ts"))
                } else if r < 0.82 {
                    self.edit(&actor, t, &f)
                } else if r < 0.92 {
                    let cmd = [
                        "git status --short",
                        "git diff --stat",
                        "npx tsc --noEmit -p .",
                        "npm run lint -- --quiet",
                    ][self.rng.range(0, 3)];
                    let d = self.rng.between(0.3, 2.0);
                    self.bash(&actor, t, cmd, "Check the working tree", "", "", 0, d)
                } else {
                    let tests = self.rng.range(8, 30);
                    let out = format!(
                        "PASS {pkg}/test/auth.test.ts\nTests:       {tests} passed, {tests} total\n"
                    );
                    self.npm_test(&actor, t, &pkg, &out, true)
                };
            }
            t += self.rng.gap();
        }
        Child {
            k,
            actor,
            tuid,
            input,
            spawn_ts,
            branch,
            work_end: t,
        }
    }

    /// impl-k's "tests" subagent; returns the time the Agent call ended.
    fn nested(&mut self, parent: &Actor, t: f64, k: usize) -> f64 {
        let input = json!({"description": format!("run test suite for impl-{k}"), "subagent_type": "test-runner", "run_in_background": false});
        let tuid = self.pre(parent, t, "Agent", input.clone());
        let aid = self.aid();
        let a = Actor {
            aid: Some(aid.clone()),
            atype: Some("test-runner".into()),
            cwd: parent.cwd.clone(),
        };
        self.sub_start(&a, t + 0.7);
        let pkg = format!("packages/svc-{k}");
        let mut tt = t + 1.5;
        tt = self.read(&a, tt, &format!("{}/{pkg}/test/auth.test.ts", a.cwd)) + self.rng.gap();
        for _ in 0..self.rng.range(2, 3) {
            let tests = self.rng.range(20, 40);
            let out = format!("Tests:       {tests} passed, {tests} total\n");
            tt = self.npm_test(&a, tt, &pkg, &out, true) + self.rng.gap();
        }
        tt = self.grep(&a, tt, "console\\.error", &format!("{}/{pkg}", a.cwd)) + 1.0;
        self.sub_stop(&a, tt, "All tests pass with the new HTTP client.");
        self.agent_post(parent, tt + 0.15, &tuid, input, &aid, t);
        tt + 0.15
    }

    /// Replays git operations in time order into observations.
    fn emit_git(&mut self) {
        let mut ops = std::mem::take(&mut self.ops);
        ops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut seq = 1000u64;
        let mut main_head = mix(0);
        let mut wts: Vec<(String, String, String)> = Vec::new(); // path, branch, head
        let mut heads: HashMap<String, String> = HashMap::new();
        for (ts, op) in ops {
            let mut merged = Vec::new();
            seq += 1;
            match op {
                GitOp::Init => {}
                GitOp::Add { path, branch } => {
                    let h = main_head.clone();
                    heads.insert(branch.clone(), h.clone());
                    wts.push((path, branch, h));
                }
                GitOp::Commit { branch } => {
                    let h = mix(seq);
                    heads.insert(branch.clone(), h.clone());
                    for w in wts.iter_mut().filter(|w| w.1 == branch) {
                        w.2 = h.clone();
                    }
                }
                GitOp::Merge { branch } => {
                    let commit = heads.get(&branch).cloned().unwrap_or_default();
                    main_head = commit.clone();
                    merged.push(MergedBranch {
                        branch,
                        commit,
                        ts: round_ms(ts),
                    });
                }
                GitOp::Remove { branch } => wts.retain(|w| w.1 != branch),
            }
            let mut worktrees = vec![WorktreeInfo {
                path: REPO.into(),
                branch: Some("main".into()),
                head: main_head.clone(),
                is_main: true,
            }];
            worktrees.extend(wts.iter().map(|(p, b, h)| WorktreeInfo {
                path: p.clone(),
                branch: Some(b.clone()),
                head: h.clone(),
                is_main: false,
            }));
            self.out.push(Input::Git(GitObservation {
                ts: round_ms(ts),
                repo: REPO.into(),
                main_branch: "main".into(),
                main_head: main_head.clone(),
                worktrees,
                merged,
            }));
        }
    }
}

/// All inputs of one simulated session starting at `t0`, sorted by ts.
pub fn generate(cfg: &SimConfig, t0: f64) -> Vec<Input> {
    let mut b = B {
        out: Vec::new(),
        rng: Rng(cfg.seed ^ 0xA076_1D64_78BD_642F),
        sid: cfg.session_id.clone(),
        tu: 0,
        ops: Vec::new(),
    };
    let t0a = Actor {
        aid: None,
        atype: None,
        cwd: REPO.into(),
    };
    let n = cfg.implementers;

    // Prompt and planning.
    let mut e = b.raw(t0, "UserPromptSubmit", &t0a);
    e.extra = Some(json!({"prompt": PROMPT}));
    b.push(e);
    b.git(t0 + 0.2, GitOp::Init);
    let mut t = t0 + 1.5;
    t = b.read(&t0a, t, &format!("{REPO}/README.md")) + b.rng.between(0.8, 3.0);
    t = b.read(&t0a, t, &format!("{REPO}/package.json")) + b.rng.between(0.8, 3.0);
    t = b.glob(&t0a, t, "packages/*/package.json") + b.rng.between(0.8, 3.0);
    t = b.grep(&t0a, t, "axios", "packages") + b.rng.between(0.8, 3.0);
    t = b.grep(&t0a, t, "legacyClient", "packages") + b.rng.between(0.8, 3.0);
    t = b.read(&t0a, t, &format!("{REPO}/{CLIENT_TS}")) + b.rng.between(0.8, 3.0);
    t = b.read(&t0a, t, &format!("{REPO}/docs/http-client.md")) + b.rng.between(0.8, 3.0);
    t = b.glob(&t0a, t, "packages/**/src/auth*.ts") + b.rng.between(0.8, 3.0);
    t = b.grep(&t0a, t, "Authorization", "packages") + b.rng.between(0.8, 3.0);
    t = b.read(&t0a, t, &format!("{REPO}/packages/svc-1/src/auth.ts")) + b.rng.between(3.0, 8.0);

    // Spawn implementers within ~5 s.
    let spawn0 = t;
    let mut children: Vec<Child> = Vec::new();
    let mut end4 = 0.0;
    for k in 1..=n {
        let ts = spawn0 + 4.5 * (k - 1) as f64 / n as f64 + b.rng.between(0.0, 0.05);
        let input = json!({"description": format!("impl-{k} session"), "subagent_type": "general-purpose", "isolation": "worktree", "run_in_background": true});
        let tuid = b.pre(&t0a, ts, "Agent", input.clone());
        let min_end = if cfg.conflict && k == 7 {
            end4 + 25.0
        } else {
            0.0
        };
        let c = b.child(&format!("impl-{k}"), k, ts, tuid, input, cfg, min_end);
        if k == 4 {
            end4 = c.work_end;
        }
        children.push(c);
    }

    // Children finish; T0 merges them one at a time in completion order.
    children.sort_by(|a, c| a.work_end.partial_cmp(&c.work_end).unwrap());
    let mut cur = 0.0f64;
    for c in &children {
        let mut stop = c.work_end + 0.6;
        if cfg.conflict && c.k == 7 {
            // T0 tries to merge impl-7 and hits a conflict; impl-7 rebases afterwards.
            let tm = (stop + 1.0).max(cur);
            let out = "Auto-merging src/api/client.ts\nCONFLICT (content): Merge conflict in src/api/client.ts\nAutomatic merge failed; fix conflicts and then commit the result.\n";
            let end = b.bash(
                &t0a,
                tm,
                &format!("git merge {}", c.branch),
                "Merge impl-7",
                out,
                "",
                1,
                1.4,
            );
            let end = b.bash(
                &t0a,
                end + 1.0,
                "git merge --abort",
                "Abort the conflicted merge",
                "",
                "",
                0,
                0.3,
            );
            cur = end + 1.0;
            let tr = end + 4.0;
            let end = b.bash(
                &c.actor,
                tr,
                "git rebase main",
                "Rebase onto main",
                "Successfully rebased and updated refs/heads/worktree-impl-7.\n",
                "",
                0,
                1.8,
            );
            b.git(
                end + 1.2,
                GitOp::Commit {
                    branch: c.branch.clone(),
                },
            );
            let end = b.npm_test(
                &c.actor,
                end + 3.0,
                "packages/svc-7",
                "Tests:       24 passed, 24 total\n",
                true,
            );
            stop = end + 1.0;
        }
        b.sub_stop(
            &c.actor,
            stop,
            &format!("impl-{} done: auth migrated to the new HTTP client.", c.k),
        );
        let aid = c.actor.aid.clone().unwrap_or_default();
        b.agent_post(
            &t0a,
            stop + 0.15,
            &c.tuid,
            c.input.clone(),
            &aid,
            c.spawn_ts,
        );
        cur = merge(
            &mut b,
            &t0a,
            (stop + 1.5).max(cur),
            &format!("impl-{}", c.k),
            &c.branch,
        );
    }

    if cfg.failing_test {
        let t = cur + 1.0;
        let out = "FAIL e2e/checkout.e2e.ts\nTests:       41 passed, 2 failed, 43 total\n";
        let t = b.npm_test(&t0a, t, "", out, false) + 4.0;
        let input = json!({"description": "fix-e2e", "subagent_type": "general-purpose", "isolation": "worktree", "run_in_background": true});
        let tuid = b.pre(&t0a, t, "Agent", input.clone());
        let c = fixer(&mut b, t, tuid, input);
        let stop = c.work_end + 0.6;
        b.sub_stop(
            &c.actor,
            stop,
            "Fixed the two failing e2e tests; suite is green.",
        );
        let aid = c.actor.aid.clone().unwrap_or_default();
        b.agent_post(
            &t0a,
            stop + 0.15,
            &c.tuid,
            c.input.clone(),
            &aid,
            c.spawn_ts,
        );
        cur = merge(&mut b, &t0a, stop + 1.5, "fix-e2e", &c.branch);
    }

    // Reviewers: read-only Explore agents in the main repo.
    let mut t = cur + 2.0;
    let mut last = t;
    let mut revs = Vec::new();
    for j in 1..=cfg.reviewers {
        let ts = t + 0.4 * (j - 1) as f64;
        let input = json!({"description": format!("review impl-{j} diff"), "subagent_type": "Explore", "run_in_background": true});
        let tuid = b.pre(&t0a, ts, "Agent", input.clone());
        let aid = b.aid();
        let a = Actor {
            aid: Some(aid.clone()),
            atype: Some("Explore".into()),
            cwd: REPO.into(),
        };
        b.sub_start(&a, ts + 0.7);
        let mut tt = ts + 1.5;
        for i in 0..b.rng.range(5, 12) {
            let pkg = format!("packages/svc-{}", (j + i) % n.max(1) + 1);
            tt = match i % 3 {
                0 => b.read(&a, tt, &format!("{REPO}/{pkg}/src/auth.ts")),
                1 => b.grep(&a, tt, "axios|legacyClient", &format!("{REPO}/{pkg}")),
                _ => b.read(&a, tt, &format!("{REPO}/{pkg}/src/http.ts")),
            } + b.rng.between(0.5, 6.0);
        }
        b.sub_stop(&a, tt, "No issues found; the migration looks consistent.");
        revs.push((tuid, input, aid, ts, tt));
        last = last.max(tt);
    }
    for (tuid, input, aid, ts, tt) in revs {
        b.agent_post(&t0a, tt + 0.15, &tuid, input, &aid, ts);
        last = last.max(tt + 0.15);
    }
    t = last + 2.0;
    let mut e = b.raw(t, "Stop", &t0a);
    e.extra = Some(json!({"last_message": "All packages now use the new HTTP client."}));
    b.push(e);

    b.emit_git();
    b.out.sort_by(|a, c| a.ts().partial_cmp(&c.ts()).unwrap());
    // `t0` is the session start; shift is applied by callers.
    b.out
}

/// T0 merges `branch` into main and removes its worktree; returns T0's next free time.
fn merge(b: &mut B, t0a: &Actor, t: f64, name: &str, branch: &str) -> f64 {
    let d = b.rng.between(0.6, 2.0);
    let out = format!(
        "Merge made by the 'ort' strategy.\n packages/{name}/src/auth.ts | 14 +++++-----\n 3 files changed, 21 insertions(+), 9 deletions(-)\n"
    );
    let end = b.bash(
        t0a,
        t,
        &format!("git merge {branch}"),
        &format!("Merge {name}"),
        &out,
        "",
        0,
        d,
    );
    b.git(
        end + 1.2,
        GitOp::Merge {
            branch: branch.into(),
        },
    );
    let rm = b.bash(
        t0a,
        end + 2.5,
        &format!("git worktree remove .claude/worktrees/{name}"),
        "Remove merged worktree",
        "",
        "",
        0,
        0.5,
    );
    b.git(
        rm + 1.0,
        GitOp::Remove {
            branch: branch.into(),
        },
    );
    rm + 1.0
}

fn fixer(b: &mut B, spawn_ts: f64, tuid: String, input: Value) -> Child {
    let name = "fix-e2e";
    let wt = format!("{REPO}/.claude/worktrees/{name}");
    let branch = format!("worktree-{name}");
    let aid = b.aid();
    let a = Actor {
        aid: Some(aid),
        atype: Some("general-purpose".into()),
        cwd: wt.clone(),
    };
    b.git(
        spawn_ts + 0.6,
        GitOp::Add {
            path: wt.clone(),
            branch: branch.clone(),
        },
    );
    b.sub_start(&a, spawn_ts + 0.8);
    let mut t = spawn_ts + 2.0;
    t = b.read(&a, t, &format!("{wt}/e2e/checkout.e2e.ts")) + b.rng.gap();
    t = b.grep(&a, t, "waitForSelector", &format!("{wt}/e2e")) + b.rng.gap();
    t = b.read(&a, t, &format!("{wt}/packages/svc-3/src/http.ts")) + b.rng.gap();
    t = b.edit(&a, t, &format!("{wt}/e2e/checkout.e2e.ts")) + b.rng.gap();
    t = b.edit(&a, t, &format!("{wt}/packages/svc-3/src/http.ts")) + b.rng.gap();
    t = b.npm_test(&a, t, "", "Tests:       43 passed, 43 total\n", true) + 1.0;
    t = b.bash(&a, t, "git add -A && git commit -m \"fix e2e checkout flow\"", "Commit changes", "[worktree-fix-e2e 9f3c2ab] fix e2e checkout flow\n 2 files changed, 6 insertions(+), 3 deletions(-)\n", "", 0, 0.6);
    b.git(
        t + 1.2,
        GitOp::Commit {
            branch: branch.clone(),
        },
    );
    Child {
        k: 0,
        actor: a,
        tuid,
        input,
        spawn_ts,
        branch,
        work_end: t,
    }
}
