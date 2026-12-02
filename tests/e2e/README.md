# End-to-end checks

`run.sh` builds nothing; it needs `target/release/agent-tree` (`cargo build --release`), `node`, `curl`, and the `playwright` npm package with Chromium installed (set `NODE_PATH` if it is installed globally).

```sh
cargo build --release
NODE_PATH=$(npm root -g) tests/e2e/run.sh
```

It does three things and stops every server it starts:

1. `agent-tree demo --implementers 40 --speed 60`, then `demo.js`: loads the viewer in Chromium, saves a screenshot, fails on any console error, and runs a scripted zoom/pan/scroll sequence while sampling `requestAnimationFrame` deltas (fails above 33 ms average).
2. `agent-tree install --settings <temp>`: checks that 9 events are added, existing settings survive, a second run changes nothing, and `uninstall` removes only our entries.
3. Pipes realistic hook payloads into `agent-tree hook --log <temp>`, serves that log with `agent-tree serve --log`, and `hook.js` checks the session appears; then appends one more event and checks the session updates.

Environment: `E2E_OUT` (output dir for screenshots and logs, default a fresh temp dir), `AGENT_TREE_BIN`, `PORT_DEMO` (7878), `PORT_LIVE` (7879). `demo.js` and `hook.js` can also be run by hand against a running server.
