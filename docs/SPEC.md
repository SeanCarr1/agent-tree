# agent-tree: spec

A local tool that shows a Claude Code session as a live thread/profiler view. Each agent is a thread, tool calls are slices, spawning is a fork, a subagent finishing is a join, and merging into main goes through a merge bus. File contention looks like lock contention, and worktrees look like cores.

The design reference is the "6 · Swarm view" board on the design canvas. The viewer should match its visual language: warm dark terminal palette, JetBrains Mono, thread tracks with tool slices, fork/join arrows, a mutex lane, a merge bus, a utilization strip and a scheduler panel.

## 1. Architecture and language choice

```
Claude Code ──(async command hook)──▶ agent-tree hook ──append──▶ events.jsonl
                                                                      │ tail
git (poll 2s) ──▶ GitWatcher ──GitObservation──┐                      ▼
                                               └──────────────▶ Model (fold) ──Delta──▶ SSE ──▶ viewer (Canvas 2D)
```

There is one Rust binary, `agent-tree`, with subcommands `hook`, `install`, `uninstall`, `serve`, `demo` and `replay`. The viewer is static HTML/JS/CSS with no build step, embedded in the binary with `include_str!`.

- **Why Rust:** the hook runs on every tool call of every agent, so a ~1 ms native start beats ~50 ms for Node. A single static binary has no runtime dependency. Replaying large logs stays fast and memory is low.
- **Why JS for the viewer:** rendering is the real performance cost, and the browser's Canvas 2D is where that is decided. WASM would add a toolchain without speeding up drawing.
- **Network:** the server binds 127.0.0.1 only. Nothing leaves the machine.

Crates: serde, serde_json, anyhow, regex, clap, tokio, axum 0.8 and tokio-stream (see Cargo.toml). File locking uses `std::fs::File::lock` (std, Rust ≥ 1.89). Do not add crates without a strong reason, and note any you add in your ticket report.

## 2. Hook and log (`src/hook.rs`, `src/install.rs`, ticket T1)

### 2.1 Claude Code hook payload (stdin JSON), as documented

- **Common fields:** `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `permission_mode`, `prompt_id`. Inside a subagent there are also `agent_id` and `agent_type`; if `agent_id` is absent, the event came from the main agent.
- **`PreToolUse`:** `tool_name`, `tool_input`, `tool_use_id`.
- **`PostToolUse`:** the same plus `tool_response` and an optional `duration_ms`. When the call failed, `tool_response` is a plain **string** of error text. `PostToolUseFailure` may also exist; treat it as PostToolUse with `ok=false`.
- **`SubagentStart`:** `agent_id`, `agent_type`.
- **`SubagentStop`:** `agent_id`, `agent_type`, `agent_transcript_path`, `last_assistant_message`, `stop_hook_active`.
- **Others:** `SessionStart` (`source`, `model`), `SessionEnd` (`reason`), `UserPromptSubmit` (`prompt`) and `Stop`.
- **Agent tool:** spawns subagents, with `tool_name` "Agent" (older versions call it "Task"). Its `tool_input` has `description`, `prompt`, `subagent_type`, and may have `isolation` and `run_in_background`. Its PostToolUse `tool_response` contains `agentId`, `status`, `content` and `totalTokens`.
- **Worktrees** created by Claude Code live at `<repo>/.claude/worktrees/<name>/` on branch `worktree-<name>`. Users and agents also create worktrees elsewhere with `git worktree add`.

These fields come from the docs. Real payloads may differ, so be defensive: every field is optional, and unknown fields are ignored.

### 2.2 Compaction (`hook::compact`)

Produce a `RawEvent` (src/event.rs) with `ts = now`, `ev`, `sid`, `aid`, `atype`, `cwd`, `tool`, `tuid` and `dur_ms`.

- **`input`:** keep only these keys when present: `file_path`, `path`, `notebook_path`, `pattern`, `glob`, `url`, `query`, `description`, `subagent_type`, `isolation`, `run_in_background`, and `command` truncated to 300 chars. Leave out `prompt` and file contents.
- **`resp`:**
  - Agent tool: keep `agentId`, `status` and `totalTokens`.
  - Bash: keep `exit_code` or `exitCode` when present, `interrupted`, and the last 600 chars of `stdout` and of `stderr` as `stdout_tail` / `stderr_tail`.
  - String response (failure): `{"error": <first 300 chars>}`.
  - Other tools: keep `filePath`, `type` and `numFiles`, plus nothing large.
- **`ok`:** set on PostToolUse(Failure). It is false when the response is a string, when `is_error` is true, when the event is PostToolUseFailure, or when Bash has a non-zero exit code. Otherwise it is true.
- **`extra`:**
  - `UserPromptSubmit`: `{"prompt": first 200 chars}`.
  - `SubagentStop`: `{"agent_transcript_path", "last_message": first 300 chars}`.
  - `SessionStart`: `{"source", "model"}`.
  - `SessionEnd`: `{"reason"}`.
- **Size cap:** a serialized line is at most 8 KiB. If it's larger, drop `resp` tails first, then `extra`.
- **Missing fields:** return None if `session_id` or `hook_event_name` is missing.

### 2.3 Append (`hook::run_hook`)

- Create the parent directory if needed.
- Open the log with append and create, take an exclusive `File::lock`, `write_all(line + "\n")` in a single call, then unlock.
- Rotate: if the log is over 200 MiB before writing, rename it to `events.<unix_ts>.jsonl` (under the lock).
- Never panic and never print. `main` ignores the error and exits 0.
- Performance target: under 3 ms wall time per invocation on a warm cache (release build). Add a test or bench note showing it.

### 2.4 Install

`install` edits a Claude Code settings.json, preserving every other key and hook.

- **Events:** for each of `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `SubagentStart`, `SubagentStop` and `Stop`, append a matcher group `{"hooks":[{"type":"command","command":"<abs binary> hook","async":true,"timeout":10}]}`. Add `"matcher":"*"` only for PreToolUse, PostToolUse, PostToolUseFailure, SubagentStart and SubagentStop.
- **Idempotent:** recognize our entries by a command ending in ` hook` whose binary file name is `agent-tree`. Update them in place when they already exist.
- **Uninstall:** removes exactly our entries, and drops any matcher group or event key left empty.
- **`--dry-run`:** prints the resulting JSON and does not write.
- **Writing:** pretty-printed, via a temp file plus rename, with a `.bak` backup of the original.

## 3. Model (`src/model/`, ticket T2)

`Model::ingest(&Input)` folds raw events and git observations into per-session state. The state is exposed as a `protocol::Snapshot` and incremental `protocol::Delta`s (src/protocol.rs is the contract with the viewer). Upsert semantics: a delta carries the **full current value** of every entity that changed since the last `take_delta`, plus `now` (max ts seen) and a seq number that increases.

### Threads
- The first event of a session creates `T0` (main agent, label "main").
- `SubagentStart` with a new `agent_id` creates the next `Tn`. If an event arrives with an unknown `aid` before SubagentStart, the thread is created lazily.
- **Parent linking:**
  1. When the Agent tool's PostToolUse `resp.agentId` names the agent, the thread that made that Agent call is the parent. This is definitive and can re-parent the thread.
  2. Otherwise, heuristically: the most recent still-open Agent slice whose `input.subagent_type` equals the new thread's `agent_type` and that has no child yet. Its thread is the parent.
  3. Fallback: T0.
- **Label:** the matched Agent call's `input.description`, else agent_type.
- `end` is the time of SubagentStop for subagents. For T0 it is SessionEnd, else None.
- **State:**
  - `running` while the thread has an open slice or had an event in the last 30 s.
  - `joining` while it has no open slice and at least one of its forked children is not done.
  - `blocked` when it holds a file whose contention has `conflict: true` and its branch is not merged.
  - `done` after stop/end.
  - `failed` if its last tool call failed and it then stopped.

  Recompute state when `now` advances: any input advances `now`.

### Slices
- PreToolUse opens a slice with `id = tuid` (or `"<sid>:<seq>"` if there is no tuid), on the thread of `aid` (T0 if absent). PostToolUse with the same tuid closes it: `end` is the event's ts. Use `start + dur_ms/1000` only if no PreToolUse was seen, in which case also set `start = ts - dur_ms/1000`. Set `ok`.
- **kind:**
  - Read, NotebookRead → `read`.
  - Edit, Write, MultiEdit, NotebookEdit → `edit`.
  - Bash → `bash`, or `test` when the command matches `\b(test|pytest|jest|vitest|mocha|rspec|go test|cargo test|cargo nextest|npm (run )?test|pnpm (run )?test|yarn test|make test)\b`.
  - Grep, Glob, LS → `search`.
  - WebFetch, WebSearch → `web`.
  - Agent, Task → `agent`.
  - anything else → `other`.
- **label:**
  - `"<Tool> <basename of file_path/path>"` for file tools.
  - `"Bash <command, first 40 chars>"` for Bash.
  - `"Grep <pattern>"` for Grep.
  - `"Agent <description>"` for Agent.
  - otherwise the tool name.
- **detail:** `{"input":…, "resp":…}`.

### Forks, joins, groups
- A Fork `{id:"F<child>", parent, child, t: child start}` per subagent. `join_t` is set on SubagentStop.
- **Groups:** children of the same parent with the same agent_type whose start times are within 10 s of the previous sibling form a group once there are ≥ 3 of them. `id "G<n>"`, label `"<agent_type> ×<count>"`. Set `thread.group`. A late sibling joins the open group.

### Worktrees
- From git observations, upsert a `Worktree` for every non-main worktree: name = directory name, `created` = first seen, `removed` when it disappears.
- **Binding a thread to a worktree:** when a thread's event `cwd` is inside a worktree path (or inside `/.claude/worktrees/<name>`), set `thread.worktree` and `thread.branch`, and `worktree.thread` if unset. Bash commands of the form `cd <path> && …` also count. The longest matching worktree path wins.

### Merges (merge bus)
- **Queued:** when a thread that is bound to a branch ends, upsert Merge `merge:<branch>` with `queued_t` = its end.
- **Rebase:** a Bash command containing `git rebase` and run in that branch's worktree (or naming the branch) sets `rebase_t`.
- **Merged:** GitObservation `merged` entries set `merged_t` = observation ts.
- **Conflict:** Bash output (`stdout_tail`/`stderr_tail`) containing `CONFLICT` sets `conflict: true` on the merge of the branch that bash ran in, or on the branch named in the `git merge` command.

### Contention (locks)
- **Edits:** every edit-kind slice with a file path, run by a thread that has a branch, records a hold. Paths are relative to that thread's worktree root (fall back to the raw path).
- **Holds:** `holders[]` gets one Hold per thread, `from` = first edit, `to` = that branch's `merged_t`.
- **Emit:** only files with ≥ 2 holders whose hold intervals overlap.
- **Conflict:** set `conflict: true` when output like `CONFLICT (content): Merge conflict in <path>` names the path.

### Tests
- A `test`-kind slice also produces a TestRun (`id = "test:<slice id>"`). `ok` comes from the slice.
- **summary:** the first match in the output tails of `(\d+) (passed|passing)` and `(\d+) (failed|failing)`, formatted like "41 passed, 2 failed". Otherwise the command, truncated to 60 chars.

### Sessions
- `SessionInfo`:
  - `started`/`last` = min/max ts.
  - `title` = first UserPromptSubmit prompt.
  - `cwd` = first cwd.
  - `repo` = the repo from git observations whose path is a prefix of cwd.
  - `live` = last event within 10 min of `now` and no SessionEnd.
- `sessions()` is sorted by `last`, newest first.

### Performance
Ingest must be O(log n) or O(1) per event: use hash maps keyed by id and per-thread indices. The model must handle 1M events and 50k open + closed slices per session. Snapshots of a 50k-slice session must serialize in under 100 ms (release). Cover this in a test or bench.

## 4. Git watcher (`src/git.rs`, ticket T3)

- **How it runs git:** shell out to the `git` binary with `-C <repo>`. Use the porcelain/plumbing commands `git worktree list --porcelain`, `git rev-parse`, `git merge-base --is-ancestor` and `git for-each-ref`. No libgit2.
- **Main branch:** the main worktree's checked-out branch (usually main or master).
- **`poll(ts)`:**
  - Track the last-known head of every non-main branch ever seen in a worktree. Branches named `worktree-*` count even with no worktree, via `refs/heads/worktree-*`.
  - A branch counts as **merged** once its remembered head is an ancestor of the main head **and** the head differs from the commit it was first seen at. A fresh branch with no commits is never merged.
  - Report each merge once, in `merged`.
  - Return Some only when something changed: worktree set, main head, or new merges.
- **`find_repo_root(cwd)`:** `git rev-parse --path-format=absolute --git-common-dir`, then its parent directory (handles linked worktrees). Return None when cwd is outside a repo.
- **Cost:** a poll costs at most 2 + N git invocations (N = branches not yet known to be merged), and nothing when there are no worktrees.
- **Tests:** use temp repos with real `git` (set user.name/email in the test). Cover: worktree add, commit, merge (merge commit and fast-forward), rebase then merge, worktree removed after merge, and branch deleted after merge.

## 5. Simulator (`src/sim.rs`, ticket T4)

`generate(cfg, t0)` returns a realistic, deterministic `Vec<Input>` sorted by ts, covering about 20 simulated minutes for 9 implementers. It's used by `agent-tree demo`, by viewer development and by tests.

**Scenario:** "Move auth to the new HTTP client across all N packages".
- T0 plans: Read, Grep and Glob calls.
- T0 makes N Agent calls within ~5 s, with subagent_type "general-purpose", isolation "worktree" and descriptions like "impl-3 session". Each is followed by SubagentStart, and PostToolUse with `resp.agentId` arrives when the child stops. Children run in `<repo>/.claude/worktrees/impl-<k>` on branch `worktree-impl-<k>`.
- Each child does 15–60 tool calls: Read, Grep, Edit, Bash (npm test), with realistic gaps of 0.5–20 s, then SubagentStop.
- If `nested_subagent`: impl-6 spawns a "tests" subagent in its own worktree.
- If `conflict`: impl-4 and impl-7 both edit `src/api/client.ts`. impl-4 merges first. T0's `git merge` of impl-7 outputs `CONFLICT (content): Merge conflict in src/api/client.ts`, then impl-7 runs `git rebase main` and is merged.
- **Merges:** T0 merges branches as children finish (Bash `git merge worktree-impl-<k>`), emitting matching `GitObservation`s. Worktrees appear at spawn, `merged` entries appear at merge, and worktrees are removed after merge.
- **Reviewers:** `reviewers` Explore-type agents run after all merges, read-only in the main repo.
- If `failing_test`: T0 runs `npm test` with output tail "41 passed, 2 failed" and ok=false, then spawns a fixer ("fix-e2e") in a new worktree. The fixer runs `npm test` again with "43 passed", then is merged.
- `UserPromptSubmit` comes first, `Stop` last.
- **Seeds:** use a small built-in PRNG (xorshift or splitmix); add no rand crate. The same seed gives identical output.
- **Tests:**
  - ts is non-decreasing.
  - Every PreToolUse has a matching PostToolUse.
  - Implementer count matches cfg.
  - Serde round-trips.
  - It scales to `implementers: 40` in under 50 ms.

## 6. Server (`src/server.rs`, ticket T5)

`serve(opts)`:
- **Sources:**
  - Live mode: tail `log_path` from the beginning. Poll every 100 ms, track the byte offset, and buffer a partial trailing line. On rotation (file shrinks or its inode changes), start over at offset 0 of the new file. Parse each line as RawEvent and skip bad lines.
  - `demo`: run `sim::generate` with `t0 = now - 60 s`, then feed the inputs on a paced clock. Inputs with `ts ≤ t0 + elapsed*speed` are ingested, with their timestamps shifted so the session looks live.
  - `replay`: the same pacing, applied to a file.
- **Git:** for every live session whose cwd is in a repo, keep one GitWatcher per repo root and poll every 2 s. Feed observations into the model. Stop polling a repo when none of its sessions are live.
- **One task owns the Model** (no locks in the hot path). It ingests inputs, and every 100 ms calls `take_delta` for each session with subscribers and broadcasts the delta (tokio broadcast or watch per session).
- **HTTP (axum)** on 127.0.0.1:port:
  - `GET /` → index.html. `GET /app.js`, `GET /style.css`: embedded, or from `viewer_dir` when set.
  - `GET /api/sessions` → `[SessionInfo]`.
  - `GET /api/sessions/:id/snapshot` → Snapshot.
  - `GET /api/sessions/:id/stream` → SSE. The first event is `snapshot` (data: Snapshot JSON), then `delta` events (data: Delta JSON). A keep-alive comment goes out every 15 s, and the stream closes if the client lags too far behind (it can reconnect and get a fresh snapshot).
  - `GET /api/health` → "ok".
- **Startup:** if `open` is set, open the browser (`xdg-open`, `open` or `start`; ignore failure). Print the URL on start.
- **Tests:** an integration test spawns the server on port 0 with a temp log, appends lines, and reads the stream.

## 7. Viewer (`viewer/`, tickets T6 and T7)

`viewer/index.html`, `viewer/app.js` (ES modules allowed via `<script type="module">`; split into several files only if each is listed in server embedding, so coordinate through the ticket) and `viewer/style.css`. No external network: no CDN and no web fonts. Font stack: `"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace`.

**Palette:**

| Token | Value |
|---|---|
| bg | #17130f |
| panel | #1f1a14 |
| line | #3a3128 |
| grid | #2a231b |
| text | #e8dcc8 |
| muted | #a89a85 |
| main/T0 | #f2a65a |
| running | #7fb8f0 |
| done | #6e9e7c |
| conflict/blocked | #f0a35a |
| failed | #f08a8a |

Slice kinds:

| Kind | Color |
|---|---|
| read | #7fb8f0 |
| edit | #b99be0 |
| bash | #e0c36a |
| test | #e0c36a, with a ✓/✗ end marker |
| search | #6fc7b8 |
| web | #8fb3a0 |
| agent | #f2a65a |
| other | #a89a85 |

**Data flow:** the viewer fetches `/api/sessions`, picks the newest live session (or the one in `#<id>`), and opens the SSE stream. It applies the snapshot, then merges deltas by id into Maps. A session picker sits in the header.

**Dev without the server:** `viewer/dev/fake.js` produces a Snapshot plus timed Deltas that follow protocol.rs exactly (9 implementers, nested subagent, conflict, failing test, fixer). Open `index.html?fake=1`.

**Layout:**
- Header: title, session title, counts, live indicator, session picker.
- Main: one `<canvas>` holding the track area. From top to bottom:
  - time axis
  - T0 track
  - MERGE BUS lane
  - MUTEX lanes, one per contended file
  - thread tracks, tree-ordered with groups collapsible
  - ACTIVE THREADS utilization strip at the bottom (stacked running / joining / blocked)
- Left: label column drawn on the same canvas, so scrolling stays in sync.
- Right: a DOM rail with NOW, FORK/JOIN, LOCK CONTENTION and TESTS cards, a SCHEDULER panel (worktrees as cores, plus the merge queue as run queue), the legend, and a details panel for the selected slice or thread.

**Interaction:**
- Wheel or trackpad: scroll vertically.
- Ctrl/⌘-wheel or pinch: zoom time around the cursor.
- Shift-wheel or drag: pan time.
- `f`: follow now (auto on when the view's right edge is at now).
- `0`: fit whole session.
- Click a slice or thread: details.
- Click a group header: collapse or expand (collapsed shows one aggregated bar).
- `/`: filter threads by text.
- Hover: tooltip.

**Performance targets:**
- 60 fps pan/zoom with 100 threads and 50k slices.
- Draw only on change (dirty flag + requestAnimationFrame).
- Per-thread slices kept sorted by start; binary-search the visible range.
- Slices narrower than 1 px merge into density runs.
- Text only when the slice is wider than its label.
- Canvas scaled by devicePixelRatio.
- Delta merge is O(changed).
- No per-frame allocations in the hot loop beyond small arrays.

**Accessibility:** keyboard reachable controls, a visible focus outline, and text contrast ≥ 4.5:1 for labels.

## 8. Packaging (ticket T8)

- **Plugin:** `plugin/` is a Claude Code plugin.
  - `plugin/.claude-plugin/plugin.json`.
  - `plugin/hooks/hooks.json`: the same events as §2.4, with command `"${CLAUDE_PLUGIN_ROOT}/bin/agent-tree" hook`, async.
  - `plugin/commands/agent-tree.md`: a slash command that tells Claude to run `agent-tree serve --open` in the background.
- **README:** install and use.
- **CI:** `.github/workflows/release.yml` builds release binaries for linux-x86_64, linux-aarch64, macos-aarch64, macos-x86_64 and windows-x86_64.
- **Tests:** an end-to-end test (demo server + Playwright screenshot + a perf check with 40 implementers).

## 9. Conventions

- Rust 2024, `cargo fmt`, `cargo clippy -- -D warnings` clean for your files. `cargo test` must pass.
- **Ownership:** edit only the files your ticket owns. `src/event.rs`, `src/protocol.rs`, `src/main.rs`, `src/lib.rs` and `Cargo.toml` belong to the orchestrator. If you need a change there, make the smallest one, and list it under "Contract changes" in your report.
- Commit on your ticket branch with clear messages. Do not push.
