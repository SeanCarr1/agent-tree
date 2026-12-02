#!/usr/bin/env bash
# End-to-end checks. Usage: tests/e2e/run.sh   (needs a release build, node, and the `playwright` npm package)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="${AGENT_TREE_BIN:-$ROOT/target/release/agent-tree}"
OUT="${E2E_OUT:-$(mktemp -d)}"
PORT_DEMO="${PORT_DEMO:-7878}"
PORT_LIVE="${PORT_LIVE:-7879}"
[ -x "$BIN" ] || { echo "build first: cargo build --release" >&2; exit 1; }
PIDS=()
cleanup() { for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT
wait_health() { for _ in $(seq 100); do curl -fs "http://127.0.0.1:$1/api/health" >/dev/null && return 0; sleep 0.1; done; echo "server on $1 did not start" >&2; return 1; }

echo "== 1. demo with 40 implementers =="
"$BIN" demo --implementers 40 --speed 60 --port "$PORT_DEMO" >"$OUT/demo.log" 2>&1 & PIDS+=($!)
wait_health "$PORT_DEMO"
node "$ROOT/tests/e2e/demo.js" "http://127.0.0.1:$PORT_DEMO/" "$OUT/demo.png"
kill "${PIDS[-1]}"; wait "${PIDS[-1]}" 2>/dev/null || true

echo "== 2. install into a temp settings.json =="
SETTINGS="$OUT/settings.json"
echo '{"theme":"dark","hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo keep-me"}]}]}}' >"$SETTINGS"
"$BIN" install --settings "$SETTINGS"
node -e '
const s = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
const ev = Object.keys(s.hooks);
if (s.theme !== "dark" || !JSON.stringify(s.hooks.Stop).includes("keep-me")) throw new Error("existing settings clobbered");
if (ev.length < 9) throw new Error("expected 9 events, got " + ev.length);
if (!JSON.stringify(s.hooks.PreToolUse).includes(" hook")) throw new Error("hook command missing");
console.log("settings ok:", ev.join(","));' "$SETTINGS"
"$BIN" install --settings "$SETTINGS" | grep -q "no changes needed"   # idempotent
"$BIN" uninstall --settings "$SETTINGS" >/dev/null
grep -q keep-me "$SETTINGS" && ! grep -q "agent-tree" "$SETTINGS"

echo "== 3. real hook path: hook -> log -> serve =="
LOG="$OUT/events.jsonl"; SID="e2e-session-1"; CWD="$OUT"
send() { printf '%s' "$1" | "$BIN" hook --log "$LOG"; }
send '{"session_id":"'$SID'","hook_event_name":"SessionStart","cwd":"'$CWD'","source":"startup"}'
send '{"session_id":"'$SID'","hook_event_name":"UserPromptSubmit","cwd":"'$CWD'","prompt":"fix the flaky test"}'
send '{"session_id":"'$SID'","hook_event_name":"PreToolUse","cwd":"'$CWD'","tool_name":"Bash","tool_use_id":"toolu_1","tool_input":{"command":"cargo test"}}'
send '{"session_id":"'$SID'","hook_event_name":"PostToolUse","cwd":"'$CWD'","tool_name":"Bash","tool_use_id":"toolu_1","tool_input":{"command":"cargo test"},"tool_response":{"stdout":"ok","stderr":"","interrupted":false}}'
send '{"session_id":"'$SID'","hook_event_name":"PreToolUse","cwd":"'$CWD'","tool_name":"Edit","tool_use_id":"toolu_2","tool_input":{"file_path":"'$CWD'/a.rs","old_string":"a","new_string":"b"}}'
send '{"session_id":"'$SID'","hook_event_name":"PostToolUse","cwd":"'$CWD'","tool_name":"Edit","tool_use_id":"toolu_2","tool_input":{"file_path":"'$CWD'/a.rs"},"tool_response":{"success":true}}'
send '{"session_id":"'$SID'","hook_event_name":"SubagentStart","cwd":"'$CWD'","agent_id":"agent1","agent_type":"general-purpose"}'
send '{"session_id":"'$SID'","hook_event_name":"SubagentStop","cwd":"'$CWD'","agent_id":"agent1","agent_type":"general-purpose"}'
send '{"session_id":"'$SID'","hook_event_name":"Stop","cwd":"'$CWD'"}'
send 'not json at all'   # must be swallowed
echo "log lines: $(wc -l <"$LOG")"
"$BIN" serve --log "$LOG" --port "$PORT_LIVE" >"$OUT/serve.log" 2>&1 & PIDS+=($!)
wait_health "$PORT_LIVE"
sleep 1
node "$ROOT/tests/e2e/hook.js" "http://127.0.0.1:$PORT_LIVE/" "$SID" "$OUT/hook.png"
# a hook appended while serving shows up live: session.last advances
last() { curl -fs "http://127.0.0.1:$PORT_LIVE/api/sessions" | node -e 'let d="";process.stdin.on("data",c=>d+=c).on("end",()=>console.log(JSON.parse(d)[0].last))'; }
BEFORE=$(last)
send '{"session_id":"'$SID'","hook_event_name":"UserPromptSubmit","cwd":"'$CWD'","prompt":"one more thing"}'
sleep 1.5
AFTER=$(last)
node -e 'if (!(+process.argv[2] > +process.argv[1])) { console.error("live append not seen"); process.exit(1) } console.log("live append ok")' "$BEFORE" "$AFTER"
echo "== all e2e checks passed (artifacts in $OUT) =="
