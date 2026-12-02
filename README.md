<h1 align="center">agent-tree</h1>

<p align="center"><b>Watch your Claude Code agents work, live, as threads in a profiler.</b></p>

<p align="center">
  <a href="https://github.com/SeanCarr1/agent-tree/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/SeanCarr1/agent-tree/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/SeanCarr1/agent-tree/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/SeanCarr1/agent-tree?display_name=tag&sort=semver"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-3a3128">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-6e9e7c"></a>
</p>

<p align="center">
  <img src="docs/images/live.gif" alt="agent-tree showing a live session: a main agent forks nine implementer subagents into worktrees, their tool calls stream in as colored slices, and branches merge back one by one" width="900">
</p>

When Claude Code fans a task out to nine subagents in nine git worktrees, the terminal shows you one long scroll. agent-tree shows you the shape of it: who spawned whom, what each agent is doing right now, which ones are stuck, which branches have merged, and where two agents are fighting over the same file.

It's a single small binary. A Claude Code hook records events locally, and a viewer in your browser draws them like a thread profiler.

## What you see

| On screen | In your session |
| --- | --- |
| **Thread** (one row) | The main agent, or one subagent |
| **Slice** on a thread | One tool call: Read, Edit, Bash, Grep, Agent… colored by kind |
| **Fork arrow** | An agent spawning a subagent |
| **Join arrow** | A subagent finishing and handing back |
| **Merge bus** | Each branch going queued → rebase → test → merged |
| **Mutex lane** | A file edited by two unmerged branches, with who holds it and who waits |
| **Scheduler cores** | Your worktrees, with which agent occupies each one |
| **Active threads strip** | How many agents are running, waiting on children, or blocked over time |

### The whole session at a glance

<img src="docs/images/overview.png" alt="A finished session: main forks nine implementers, the merge bus shows each branch merging, a mutex lane flags a conflict on src/api/client.ts, and the right rail summarizes forks, contention and tests" width="900">

### Merge conflicts look like lock contention

Two agents edited `src/api/client.ts`. The first to merge gets the lock; the other waits, rebases, and goes through. Click any slice to see exactly what the tool call was.

<img src="docs/images/conflict.png" alt="Zoomed in on the conflict: the mutex lane shows one agent holding the file while the other waits, the merge bus shows a long orange rebase, and the details panel shows the selected Edit call" width="900">

### Built for big fan-outs

Forty implementers still read: rows stack like a file list, color means state rather than identity, and fan-outs group under one collapsible header.

<img src="docs/images/swarm-40.png" alt="Forty implementer subagents on one screen, grouped under general-purpose ×40, with merges stepping down the merge bus" width="900">

## Quick start

**1. Install the binary** (pick your system):

<details open>
<summary><b>macOS</b></summary>

```bash
# Apple silicon (M1 and later). For Intel Macs, use x86_64-apple-darwin.
curl -L https://github.com/SeanCarr1/agent-tree/releases/latest/download/agent-tree-aarch64-apple-darwin.tar.gz | tar xz
```

```bash
sudo mv agent-tree-aarch64-apple-darwin/agent-tree /usr/local/bin/
```

If you downloaded it with a browser instead and macOS blocks it, run `xattr -d com.apple.quarantine /usr/local/bin/agent-tree`.
</details>

<details>
<summary><b>Linux</b></summary>

```bash
# x86_64. For ARM, use aarch64-unknown-linux-gnu.
curl -L https://github.com/SeanCarr1/agent-tree/releases/latest/download/agent-tree-x86_64-unknown-linux-gnu.tar.gz | tar xz
```

```bash
mkdir -p ~/.local/bin && mv agent-tree-x86_64-unknown-linux-gnu/agent-tree ~/.local/bin/
```
</details>

<details>
<summary><b>Windows</b> (PowerShell)</summary>

```powershell
Invoke-WebRequest https://github.com/SeanCarr1/agent-tree/releases/latest/download/agent-tree-x86_64-pc-windows-msvc.zip -OutFile agent-tree.zip
```

```powershell
Expand-Archive agent-tree.zip -DestinationPath $env:USERPROFILE\agent-tree
```

```powershell
[Environment]::SetEnvironmentVariable("Path", $env:Path + ";$env:USERPROFILE\agent-tree\agent-tree-x86_64-pc-windows-msvc", "User")
```

Open a new terminal afterwards so the updated `Path` applies.
</details>

<details>
<summary><b>From source</b> (any system with Rust)</summary>

```bash
cargo install --git https://github.com/SeanCarr1/agent-tree
```
</details>

**2. Try it with the built-in demo** (no Claude Code needed):

```bash
agent-tree demo --open
```

**3. Hook it up to Claude Code:**

```bash
agent-tree install
```

Restart any running Claude Code sessions, use them as usual, and open the viewer:

```bash
agent-tree serve --open
```

The viewer lives at http://127.0.0.1:7878/ and picks the newest live session. The picker in the header switches between sessions.

## Viewer controls

| Input | Action |
| --- | --- |
| Scroll | Scroll the thread list |
| Ctrl/⌘ + scroll, or pinch | Zoom time around the pointer |
| Shift + scroll, or drag | Pan in time |
| Click | Select a slice, thread, merge or file for details; click a group header to collapse it |
| `0` | Fit the whole session (keeps growing while live) |
| `f` | Follow "now" at the current zoom |
| `/` | Filter threads |
| `Esc` | Clear the selection |

## How it works

```mermaid
flowchart LR
  CC[Claude Code] -- "async hook, ~1 ms" --> H[agent-tree hook]
  H -- append --> L[(events.jsonl)]
  L -- tail --> S[agent-tree serve]
  G[git worktrees and branches] -- "poll every 2 s" --> S
  S -- "Server-Sent Events" --> V[Browser viewer]
```

- `agent-tree install` adds one async hook to `~/.claude/settings.json` for session, prompt, tool and subagent events. Your other settings and hooks are untouched, and a backup is saved to `settings.json.bak`.
- Each hook call appends one compact line to `~/.claude/agent-tree/events.jsonl` and exits. Because the hook is async, it never slows the agent down.
- `agent-tree serve` folds those events into threads, slices, forks and joins. It also watches `git worktree list` and your main branch to see merges, and streams changes to the browser.
- It doesn't require worktrees. Plain subagents show up as threads; worktrees and merges add the merge bus, mutex lanes and scheduler.

### Performance

| | |
| --- | --- |
| Hook, per tool call | ~1.4 ms median (release build) |
| Ingest | ~2.7 µs per event (1M events in 2.7 s) |
| Viewer | 100 threads × 50,000 slices at ~3 ms per frame |

The backend is Rust for a fast hook and a single dependency-free binary. The viewer is plain Canvas 2D with no frameworks: it draws only what's visible, merges sub-pixel slices, and redraws only on change.

## Privacy

Everything stays on your machine. The server binds to `127.0.0.1` only and sends nothing anywhere. No telemetry.

The log records event metadata: tool names, shell commands (truncated), file paths, the first 200 characters of each prompt, and the tail of command output. It never records file contents. Treat it like your shell history. You can delete `~/.claude/agent-tree/` at any time.

## Claude Code plugin

Each release also has an `agent-tree-plugin-<target>.zip` with the hook config, the binary and an `/agent-tree` slash command that opens the viewer. Use either the plugin or `agent-tree install`, not both, or every event is logged twice. The plugin source is in [`plugin/`](plugin).

## Uninstall

```bash
agent-tree uninstall
```

That removes only agent-tree's hook entries. Then delete the binary and, if you like, `~/.claude/agent-tree/`.

## Troubleshooting

- **Nothing shows up.** Check that `agent-tree install` reported 9 events, then restart Claude Code. The log file should grow while you work.
- **"Address already in use".** A viewer is already running: open it, or use `--port`.
- **A session shows as idle.** Sessions count as live for 10 minutes after their last event.
- **The browser didn't open.** Open the printed URL yourself.
- **Windows:** settings are in `%USERPROFILE%\.claude\settings.json` and the log in `%USERPROFILE%\.claude\agent-tree\`.

Something wrong? [Open an issue](https://github.com/SeanCarr1/agent-tree/issues) and include, if you can, a few redacted lines from `events.jsonl`.

## Development

```bash
cargo test
```

```bash
cargo build --release && tests/e2e/run.sh
```

- `agent-tree demo --viewer-dir viewer` serves the viewer from disk, so you can edit it without rebuilding.
- `viewer/index.html?fake=1` runs it on fake data with no server.
- `node docs/capture.cjs` regenerates the images in this README.

This project was built by a Claude Code orchestrator handing tickets to parallel subagents, each in its own git worktree: exactly the workflow it visualizes. The design spec and the original tickets are in [`docs/`](docs).

## License

[MIT](LICENSE)
