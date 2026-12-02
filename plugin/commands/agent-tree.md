---
description: Start the agent-tree viewer and open it in the browser
---

Start the agent-tree viewer in the background, then tell me the URL.

1. Pick the binary: use `${CLAUDE_PLUGIN_ROOT}/bin/agent-tree` if that file exists and is executable (on Windows, `agent-tree.exe`); otherwise use `agent-tree` from PATH. If neither exists, tell me to install it (see the project README) and stop.
2. Run `<binary> serve --open` as a background process (for example with the Bash tool's `run_in_background`). Do not wait for it to exit; it runs until stopped.
3. If the port is already in use, a viewer is probably already running: say so.
4. Print the URL, `http://127.0.0.1:7878/` unless the server printed a different one.
