# Tickets

Each ticket fits in one ~100k-token agent session. Work in your own git worktree on branch `ticket/<id>`; the orchestrator merges.

| id | title | owns | depends on | wave |
|----|-------|------|-----------|------|
| T1 | Hook + install | src/hook.rs, src/install.rs, tests/hook_*.rs | — | 1 |
| T2 | State model | src/model/**, tests/model_*.rs, tests/fixtures/** | — | 1 |
| T3 | Git watcher | src/git.rs, tests/git_*.rs | — | 1 |
| T4 | Simulator | src/sim.rs, tests/sim_*.rs | — | 1 |
| T6 | Viewer core (tracks, slices, axis, zoom/pan, data layer, fake data) | viewer/** | — | 1 |
| T5 | Server (tail, pacing, git polling, SSE, embedding) | src/server.rs, tests/server_*.rs | T1–T4 | 2 |
| T7 | Viewer panels (fork/join, merge bus, mutex lanes, utilization, scheduler, rail, details) | viewer/** | T6 | 2 |
| T8 | Integration, perf, plugin, README, release CI | plugin/**, README.md, .github/**, tests/e2e/** | all | 3 |
