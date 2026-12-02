# agent-tree

See what your Claude Code agents are doing, live. agent-tree turns Claude Code sessions into a thread/profiler-style view: the main agent and every subagent is a horizontal thread, tool calls are slices on it, subagent spawns are forks, and joins and merges are drawn back into the parent. Git worktrees, branches and merges show up alongside, and files touched by more than one agent are flagged as contention. It is one small binary with the viewer embedded; it runs a local web page.

## Install

Pick one.

**a. Release binary.** Download the archive for your OS from the Releases page, unpack it, and put `agent-tree` (`agent-tree.exe` on Windows) somewhere on your `PATH`.

**b. From source** (needs a recent stable Rust toolchain):

```sh
cargo install --git https://github.com/SeanCarr1/agent-tree
# or, from a checkout:
cargo build --release   # binary at target/release/agent-tree
```

## Use

```sh
agent-tree install        # registers the hook in ~/.claude/settings.json
# ...use Claude Code as usual...
agent-tree serve --open   # starts the viewer at http://127.0.0.1:7878/
```

`install` backs up your settings to `settings.json.bak`, leaves your other hooks alone, and is safe to run twice. Restart running Claude Code sessions so they pick up the hook.

No Claude Code at hand? `agent-tree demo --open` serves a simulated swarm session. Options: `--implementers N` (default 9), `--speed X` (default 20), `--port P`. `agent-tree replay <events.jsonl>` replays a recorded log.

### As a Claude Code plugin

`plugin/` is a Claude Code plugin that registers the same hooks and adds an `/agent-tree` slash command, which starts the viewer in the background. The binary is not stored in git. Release builds include a plugin zip with the binary already in `bin/`; if you use the plugin straight from a checkout, copy the binary to `plugin/bin/agent-tree` yourself. If you use the plugin, do not also run `agent-tree install`, or events are logged twice.

## Viewer controls

| Input | Action |
| --- | --- |
| Ctrl/Cmd + scroll | Zoom around the pointer |
| Shift + scroll, or horizontal scroll | Pan in time |
| Scroll | Scroll the thread list |
| Drag | Pan in time |
| Click | Select a thread, slice or group (click a group to collapse or expand it) |
| `f` | Toggle follow (stay at "now") |
| `0` | Fit the whole session |
| `/` | Filter threads |
| `Esc` | Clear filter / selection |

The picker in the header switches between sessions.

## Where things live

- Event log: `~/.claude/agent-tree/events.jsonl` (override with `AGENT_TREE_LOG` or `--log`). On Windows, `%USERPROFILE%\.claude\agent-tree\events.jsonl`.
- Claude Code settings: `~/.claude/settings.json` (Windows: `%USERPROFILE%\.claude\settings.json`).

**Uninstall:** `agent-tree uninstall` removes only agent-tree's hook entries. Then delete the binary and, if you like, the `~/.claude/agent-tree/` folder.

## Privacy

Everything stays on your machine. The server binds to `127.0.0.1` only and sends nothing anywhere. The log records event metadata: tool names, shell commands, file paths and prompt text from the hook payloads, but not file contents. Treat the log like your shell history; delete it whenever you like.

## Troubleshooting

- **Nothing shows up.** Check that `agent-tree install` reported 9 events, and restart Claude Code. Check that the log file is growing while you work.
- **"Address already in use".** A viewer is already running; use it or pass `--port`.
- **Session shows idle.** A session counts as live for 10 minutes after its last event, or until it ends.
- **Browser did not open.** Open the printed URL yourself.
- **The hook is slow or failing.** It never blocks or prints anything by design, and runs asynchronously. Run `agent-tree hook < payload.json` by hand to test.

## Windows notes

- The binary is `agent-tree.exe`; put its folder on `PATH`.
- Settings live in `%USERPROFILE%\.claude\settings.json`. `agent-tree install` writes the full quoted path of the exe into the hook command.
- For the plugin, copy the binary to `plugin\bin\` (the hook command refers to `bin/agent-tree`; if your setup does not resolve that to the `.exe`, use `agent-tree install` instead).

## Development

```sh
cargo fmt && cargo clippy -- -D warnings && cargo test
cargo build --release && tests/e2e/run.sh   # see tests/e2e/README.md
```

## License

MIT, see `LICENSE`.
