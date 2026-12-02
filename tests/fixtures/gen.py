#!/usr/bin/env python3
"""Regenerates the *.jsonl fixtures in this directory (python3 gen.py). Output is committed."""
import json, os

HERE = os.path.dirname(os.path.abspath(__file__))
T0 = 1_700_000_000.0
REPO = "/work/repo"


def raw(ts, ev, sid="s1", **kw):
    d = {"kind": "raw", "ts": round(T0 + ts, 3), "ev": ev, "sid": sid}
    d.update({k: v for k, v in kw.items() if v is not None})
    return d


def git(ts, worktrees=(), merged=(), repo=REPO):
    wts = [{"path": repo, "branch": "main", "head": "h0", "is_main": True}]
    for path, br in worktrees:
        wts.append({"path": path, "branch": br, "head": "h1", "is_main": False})
    return {"kind": "git", "ts": round(T0 + ts, 3), "repo": repo, "main_branch": "main", "main_head": "m1",
            "worktrees": wts,
            "merged": [{"branch": b, "commit": "c1", "ts": round(T0 + ts, 3)} for b in merged]}


def tool(ts, dur, tool_, tuid, input=None, resp=None, ok=True, sid="s1", aid=None, atype=None, cwd=None):
    """A Pre/Post pair."""
    return [
        raw(ts, "PreToolUse", sid, aid=aid, atype=atype, cwd=cwd, tool=tool_, tuid=tuid, input=input),
        raw(ts + dur, "PostToolUse", sid, aid=aid, atype=atype, cwd=cwd, tool=tool_, tuid=tuid, input=input,
            resp=resp, ok=ok, dur_ms=dur * 1000),
    ]


def bash(ts, dur, tuid, cmd, out="", err="", ok=True, **kw):
    return tool(ts, dur, "Bash", tuid, {"command": cmd},
                {"exit_code": 0 if ok else 1, "stdout_tail": out, "stderr_tail": err}, ok, **kw)


def write(name, evs):
    flat = []
    for e in evs:
        flat.extend(e if isinstance(e, list) else [e])
    flat.sort(key=lambda e: e["ts"])  # stable; files below may reorder on purpose via `unsorted`
    with open(os.path.join(HERE, name), "w") as f:
        for e in flat:
            f.write(json.dumps(e, separators=(",", ":")) + "\n")


def write_raw_order(name, evs):
    with open(os.path.join(HERE, name), "w") as f:
        for e in evs:
            f.write(json.dumps(e, separators=(",", ":")) + "\n")


def agent_call(ts, tuid, desc, typ="general-purpose", dur=None, agent_id=None, aid=None, atype=None, cwd=None):
    inp = {"description": desc, "subagent_type": typ, "isolation": "worktree"}
    evs = [raw(ts, "PreToolUse", aid=aid, atype=atype, cwd=cwd, tool="Agent", tuid=tuid, input=inp)]
    if dur is not None:
        evs.append(raw(ts + dur, "PostToolUse", aid=aid, atype=atype, cwd=cwd, tool="Agent", tuid=tuid, input=inp,
                       resp={"agentId": agent_id, "status": "completed", "totalTokens": 1234}, ok=True,
                       dur_ms=dur * 1000))
    return evs


def start(ts, aid, typ="general-purpose", cwd=None):
    return raw(ts, "SubagentStart", aid=aid, atype=typ, cwd=cwd)


def stop(ts, aid, typ="general-purpose", cwd=None):
    return raw(ts, "SubagentStop", aid=aid, atype=typ, cwd=cwd, extra={"last_message": "done"})


# 1. main only -------------------------------------------------------------
write("main_only.jsonl", [
    raw(0, "SessionStart", cwd=REPO, extra={"source": "startup", "model": "x"}),
    raw(1, "UserPromptSubmit", cwd=REPO, extra={"prompt": "Fix the flaky login test"}),
    raw(1.5, "UserPromptSubmit", cwd=REPO, extra={"prompt": "second prompt ignored"}),
    tool(2, 1.0, "Read", "r1", {"file_path": "/work/repo/src/login.ts"}, cwd=REPO),
    tool(4, 0.5, "Grep", "g1", {"pattern": "flaky"}, cwd=REPO),
    tool(5, 0.2, "Glob", "g2", {"pattern": "**/*.ts"}, cwd=REPO),
    tool(6, 2.0, "Edit", "e1", {"file_path": "/work/repo/src/login.ts"}, {"filePath": "/work/repo/src/login.ts"}, cwd=REPO),
    bash(9, 1.0, "b1", "ls -la /work/repo/src/some/very/long/directory/name/here", out="x", cwd=REPO),
    tool(11, 0.7, "WebFetch", "w1", {"url": "https://example.com"}, cwd=REPO),
    tool(12, 0.1, "TodoWrite", "o1", None, cwd=REPO),
    bash(13, 0.5, "b2", "false", ok=False, cwd=REPO),
    raw(14, "Stop", cwd=REPO),
])

# 2. subagents: heuristic + resp.agentId (labels corrected), group of 3 -----------
ev = [raw(0, "UserPromptSubmit", cwd=REPO, extra={"prompt": "Do three things"})]
ev += agent_call(1, "A1", "impl one")
ev += agent_call(2, "A2", "impl two")
ev += agent_call(3, "A3", "impl three")
# Children start in a different order than the Agent calls: heuristic picks the most recent slice.
ev += [start(4, "x-c"), start(5, "x-a"), start(6, "x-b")]
for i, (aid, t0) in enumerate([("x-a", 7), ("x-b", 9), ("x-c", 8)]):
    ev += tool(t0, 1.0, "Read", f"cr{i}", {"file_path": f"/work/repo/f{i}.ts"}, aid=aid, atype="general-purpose", cwd=REPO)
ev += [stop(20, "x-c"), stop(21, "x-a"), stop(22, "x-b")]
# The Agent PostToolUse arrive when children stop, naming the true mapping.
for tu, aid, tt, d in [("A1", "x-a", 22, "impl one"), ("A2", "x-b", 23, "impl two"), ("A3", "x-c", 24, "impl three")]:
    ev.append(raw(tt, "PostToolUse", cwd=REPO, tool="Agent", tuid=tu, input={"description": d, "subagent_type": "general-purpose"},
                  resp={"agentId": aid, "status": "completed", "totalTokens": 10}, ok=True))
ev.append(raw(30, "Stop", cwd=REPO))
write("subagents.jsonl", ev)

# 3. nested subagent + re-parent via resp.agentId --------------------------------
ev = []
ev += agent_call(1, "N1", "outer", typ="general-purpose")
ev.append(start(2, "n-out", "general-purpose"))
ev += agent_call(3, "N2", "scan-x", typ="Explore")  # on T0, stays open until later
ev += agent_call(4, "N3", "scan-y", typ="Explore", aid="n-out", atype="general-purpose")  # on T1
ev.append(start(5, "n-in", "Explore"))  # heuristic: most recent open Explore call = N3 (on T1)
ev += tool(6, 1, "Read", "nr1", {"file_path": "/work/repo/a"}, aid="n-in", atype="Explore")
ev.append(stop(8, "n-in", "Explore"))
ev.append(raw(9, "PostToolUse", tool="Agent", tuid="N3", aid="n-out", atype="general-purpose",
              input={"description": "scan-y", "subagent_type": "Explore"},
              resp={"agentId": "n-in", "status": "completed"}, ok=True))
ev.append(stop(10, "n-out", "general-purpose"))
# Re-parent: N2 (on T0) actually spawned n-in.
ev.append(raw(11, "PostToolUse", tool="Agent", tuid="N2", input={"description": "scan-x", "subagent_type": "Explore"},
              resp={"agentId": "n-in", "status": "completed"}, ok=True))
ev.append(raw(12, "PostToolUse", tool="Agent", tuid="N1", input={"description": "outer", "subagent_type": "general-purpose"},
              resp={"agentId": "n-out", "status": "completed"}, ok=True))
write("nested.jsonl", ev)

# 4. worktree binding via cwd and via `cd <path> &&` ------------------------------
W1 = REPO + "/.claude/worktrees/impl-1"
W2 = "/work/other-wt"
ev = [
    raw(0, "UserPromptSubmit", cwd=REPO, extra={"prompt": "worktrees"}),
    git(0.5, [(W1, "worktree-impl-1"), (W2, "feature-two")]),
]
ev += agent_call(1, "W1", "impl-1", dur=None)
ev.append(start(2, "w-1", "general-purpose", cwd=W1))
ev += tool(3, 1, "Read", "wr1", {"file_path": W1 + "/a.ts"}, aid="w-1", atype="general-purpose", cwd=W1)
ev += agent_call(4, "W2", "impl-2")
ev.append(start(5, "w-2", "general-purpose", cwd=REPO))
ev += bash(6, 1, "wb1", f"cd {W2} && ls", out="a.ts", aid="w-2", atype="general-purpose", cwd=REPO)
ev += tool(8, 1, "Read", "wr2", {"file_path": W1 + "/sub/b.ts"}, aid="w-1", atype="general-purpose", cwd=W1 + "/sub")
ev.append(git(20, [(W1, "worktree-impl-1")]))  # W2 disappears
write("worktrees.jsonl", ev)

# 5. merge queue -> rebase -> merged ----------------------------------------------
W = REPO + "/.claude/worktrees/impl-1"
ev = [raw(0, "SessionStart", cwd=REPO, extra={})]
ev += agent_call(1, "M1", "impl-1")
ev.append(git(1.5, [(W, "worktree-impl-1")]))
ev.append(start(2, "m-1", "general-purpose", cwd=W))
ev += tool(3, 1, "Edit", "me1", {"file_path": W + "/src/a.ts"}, aid="m-1", atype="general-purpose", cwd=W)
ev.append(stop(10, "m-1", "general-purpose", cwd=W))
ev += bash(12, 2, "mb1", "git rebase main worktree-impl-1", out="Successfully rebased", cwd=REPO)  # names the branch
ev += bash(15, 1, "mb2", "git merge worktree-impl-1", out="Fast-forward", cwd=REPO)
ev.append(git(16, [(W, "worktree-impl-1")], merged=["worktree-impl-1"]))
ev.append(git(30, []))
ev.append(raw(31, "SessionEnd", cwd=REPO, extra={"reason": "other"}))
write("merge.jsonl", ev)

# 6. conflict ------------------------------------------------------------------------
W4 = REPO + "/.claude/worktrees/impl-4"
W7 = REPO + "/.claude/worktrees/impl-7"
F = "src/api/client.ts"
ev = [raw(0, "UserPromptSubmit", cwd=REPO, extra={"prompt": "conflict"})]
ev.append(git(0.5, [(W4, "worktree-impl-4"), (W7, "worktree-impl-7")]))
ev += agent_call(1, "C4", "impl-4")
ev += agent_call(1.5, "C7", "impl-7")
ev += [start(2, "c-4", cwd=W4), start(2.5, "c-7", cwd=W7)]
ev += tool(3, 1, "Edit", "ce4", {"file_path": f"{W4}/{F}"}, aid="c-4", atype="general-purpose", cwd=W4)
ev += tool(5, 1, "Edit", "ce7", {"file_path": f"{W7}/{F}"}, aid="c-7", atype="general-purpose", cwd=W7)
ev += tool(7, 1, "Edit", "ce7b", {"file_path": f"{W7}/src/only7.ts"}, aid="c-7", atype="general-purpose", cwd=W7)
ev += [stop(10, "c-4", cwd=W4), stop(11, "c-7", cwd=W7)]
for tu, aid, tt, d in [("C4", "c-4", 11.2, "impl-4"), ("C7", "c-7", 11.4, "impl-7")]:
    ev.append(raw(tt, "PostToolUse", cwd=REPO, tool="Agent", tuid=tu, input={"description": d, "subagent_type": "general-purpose"},
                  resp={"agentId": aid, "status": "completed"}, ok=True))
ev += bash(12, 1, "cb4", "git merge worktree-impl-4", out="Merge made by the 'ort' strategy.", cwd=REPO)
ev.append(git(13, [(W4, "worktree-impl-4"), (W7, "worktree-impl-7")], merged=["worktree-impl-4"]))
ev += bash(14, 1, "cb7", "git merge worktree-impl-7", ok=False, cwd=REPO,
           out=f"Auto-merging {F}\nCONFLICT (content): Merge conflict in {F}\nAutomatic merge failed; fix conflicts")
ev += bash(20, 3, "cr7", "git rebase main", out="Successfully rebased", aid="c-7", atype="general-purpose", cwd=W7)
ev += bash(25, 1, "cb7b", "git merge worktree-impl-7", out="Merge made", cwd=REPO)
ev.append(git(26, [(W7, "worktree-impl-7")], merged=["worktree-impl-7"]))
write("conflict.jsonl", ev)
# Cut at the conflict moment (before the rebase) for the blocked-state assertions.
with open(os.path.join(HERE, "conflict.jsonl")) as f:
    lines = f.read().splitlines()
cut = [l for l in lines if json.loads(l)["ts"] < T0 + 20]
with open(os.path.join(HERE, "conflict_open.jsonl"), "w") as f:
    f.write("\n".join(cut) + "\n")

# 7. test runs -----------------------------------------------------------------------
ev = [raw(0, "UserPromptSubmit", cwd=REPO, extra={"prompt": "tests"})]
ev += bash(1, 3, "t1", "npm test", out="Tests: 2 failed, 41 passed", ok=False, cwd=REPO)
ev += bash(5, 3, "t2", "cargo test", out="test result: ok. 43 passed; 0 failed", cwd=REPO)
ev += bash(9, 2, "t3", "pytest -x tests/", out="no summary here", cwd=REPO)
ev += bash(12, 1, "t4", "npm run test -- --watch=false " + "x" * 80, out="7 passing", cwd=REPO)
ev += bash(14, 1, "t5", "cat tests.txt", out="", cwd=REPO)
ev.append(raw(16, "PreToolUse", tool="Bash", tuid="t6", cwd=REPO, input={"command": "yarn test"}))
write("tests.jsonl", ev)

# 8. groups ---------------------------------------------------------------------------
ev = []
for i in range(4):
    ev += agent_call(1 + i * 0.5, f"G{i}", f"g-{i}", typ="general-purpose")
ev += [start(3, "g-0"), start(5, "g-1"), start(8, "g-2"), start(17, "g-3")]  # g-3 is 9 s after g-2: joins
ev += agent_call(30, "G9", "late", typ="general-purpose")
ev.append(start(60, "g-9"))  # 43 s later: not in the group
ev += agent_call(31, "E0", "ex-0", typ="Explore") + agent_call(31.5, "E1", "ex-1", typ="Explore")
ev += [start(61, "e-0", "Explore"), start(62, "e-1", "Explore")]  # only two: no group
write("groups.jsonl", ev)

# 9. out-of-order / unknown aid ----------------------------------------------------------
ev = [
    raw(0, "UserPromptSubmit", cwd=REPO, extra={"prompt": "ooo"}),
    # Post before Pre for the same tuid (arrives later in the file).
    raw(5, "PostToolUse", tool="Read", tuid="o1", cwd=REPO, input={"file_path": "/work/repo/a.ts"}, resp={"type": "text"}, ok=True, dur_ms=2000),
    raw(3, "PreToolUse", tool="Read", tuid="o1", cwd=REPO, input={"file_path": "/work/repo/a.ts"}),
    # Post only, never a Pre: start derived from dur_ms.
    raw(10, "PostToolUse", tool="Grep", tuid="o2", cwd=REPO, input={"pattern": "foo"}, ok=True, dur_ms=1500),
    # Unknown aid before its SubagentStart (and before the Agent call that spawned it).
    raw(12, "PreToolUse", tool="Read", tuid="o3", aid="late-1", atype="Explore", cwd=REPO, input={"file_path": "/work/repo/b.ts"}),
    raw(11, "PreToolUse", tool="Agent", tuid="OA", cwd=REPO, input={"description": "explorer", "subagent_type": "Explore"}),
    raw(11.5, "SubagentStart", aid="late-1", atype="Explore"),
    raw(13, "PostToolUse", tool="Read", tuid="o3", aid="late-1", atype="Explore", cwd=REPO, input={"file_path": "/work/repo/b.ts"}, ok=True),
    raw(14, "SubagentStop", aid="late-1", atype="Explore"),
    # Slice with no tuid on a thread; Post without tuid pairs with it.
    raw(15, "PreToolUse", tool="Bash", cwd=REPO, input={"command": "echo hi"}),
    raw(16, "PostToolUse", tool="Bash", cwd=REPO, input={"command": "echo hi"}, resp={"exit_code": 0}, ok=True),
]
write_raw_order("out_of_order.jsonl", ev)
