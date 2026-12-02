// Fake data generator. Output is protocol-exact (src/protocol.rs): Snapshot / Delta objects.
// createFake({speed, startAt}) -> {snapshot(), deltas(cb, intervalMs)->stop()}; bigSnapshot(nThreads, slicesPer) for perf.
const B = 1_780_000_000; // base unix seconds
function rng(seed) { let s = seed >>> 0; return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 4294967296); }
const KINDS = ['read', 'read', 'search', 'edit', 'edit', 'bash', 'test', 'web', 'other'];
const TOOL = { read: 'Read', edit: 'Edit', bash: 'Bash', test: 'Bash', search: 'Grep', web: 'WebFetch', agent: 'Agent', other: 'TodoWrite' };
const FILES = ['client.ts', 'server.ts', 'routes.ts', 'db.ts', 'auth.ts', 'util.ts', 'schema.sql', 'README.md', 'cache.ts'];
function mkSlice(id, thread, kind, start, end, r, ok = true, labelOverride) {
  const f = FILES[Math.floor(r() * FILES.length)];
  const label = labelOverride || (kind === 'bash' ? 'Bash ' + ['ls -la', 'git status', 'npm run build', 'cat package.json'][Math.floor(r() * 4)]
    : kind === 'test' ? 'Bash npm test' : kind === 'search' ? 'Grep ' + ['TODO', 'handler', 'fetch\\(', 'export'][Math.floor(r() * 4)]
    : kind === 'web' ? 'WebFetch docs' : kind === 'other' ? 'TodoWrite' : TOOL[kind] + ' ' + f);
  return { id, thread, kind, tool: TOOL[kind], label, start, end, ok, detail: { input: { file_path: 'src/' + f }, resp: { ok } } };
}
function genThread(tid, start, end, r, prefix, kindsPool = KINDS) {
  const out = []; let t = start + 0.3, n = 0;
  while (t < end - 0.5) {
    const kind = kindsPool[Math.floor(r() * kindsPool.length)];
    const dur = kind === 'test' ? 2 + r() * 4 : kind === 'bash' ? 0.5 + r() * 3 : 0.1 + r() * 1.8;
    const e = Math.min(t + dur, end - 0.2);
    out.push(mkSlice(`${prefix}${tid}:${n++}`, tid, kind, t, e, r, r() > 0.04));
    t = e + 0.05 + r() * 0.8;
  }
  return out;
}

function buildScript() {
  const r = rng(7);
  const threads = [], slices = [], forks = [], merges = [], tests = [], worktrees = [], contention = [];
  const th = (id, label, parent, start, end, extra = {}) => { const o = { id, agent_id: id === 'T0' ? null : 'a' + id, agent_type: id === 'T0' ? null : 'general-purpose', label, parent, group: null, worktree: null, branch: null, start, end, failed: false, ...extra }; threads.push(o); return o; };
  th('T0', 'main', null, B, B + 150);
  // T0 slices
  let s0 = 0; const t0 = (kind, a, b, ok = true, lab) => slices.push(mkSlice('m:' + s0++, 'T0', kind, B + a, B + b, r, ok, lab));
  t0('read', 1, 2); t0('search', 2.3, 3.2); t0('read', 3.5, 4.5); t0('bash', 5, 6.5, true, 'Bash git status'); t0('other', 7, 7.6);
  const ends = [];
  for (let i = 1; i <= 9; i++) {
    const st = 9 + i * 1.3, en = st + 50 + r() * 30; ends.push(en);
    const T = th('T' + i, 'impl-' + i, 'T0', B + st, B + en, { worktree: 'impl-' + i, branch: 'agent/impl-' + i, group: 'G1', failed: i === 8 });
    forks.push({ id: 'F' + T.id, parent: 'T0', child: T.id, t: B + st, join_t: B + en });
    t0('agent', st - 0.5, st, true, 'Agent impl-' + i);
    slices.push(...genThread(T.id, B + st, B + en, r, 's'));
    worktrees.push({ id: 'wt:impl-' + i, name: 'impl-' + i, path: '/repo/.claude/worktrees/impl-' + i, branch: 'agent/impl-' + i, thread: T.id, created: B + st - 0.2, removed: null });
    merges.push({ id: 'merge:agent/impl-' + i, branch: 'agent/impl-' + i, thread: T.id, queued_t: B + en, rebase_t: i > 4 ? B + 100 + i * 2.5 - 9 : null, merged_t: B + 100 + i * 2.5, conflict: i === 5 });
  }
  // nested subagent under T6
  const st6 = threads.find(x => x.id === 'T6').start; const n = th('T10', 'impl-6.1 helper', 'T6', st6 + 12, st6 + 28);
  forks.push({ id: 'FT10', parent: 'T6', child: 'T10', t: n.start, join_t: n.end });
  slices.push(mkSlice('a6', 'T6', 'agent', n.start - 0.2, n.end, r, true, 'Agent impl-6.1 helper'));
  slices.push(...genThread('T10', n.start, n.end, r, 's'));
  // main joins/merges
  let k = 100; for (let i = 1; i <= 9; i++) t0('bash', k + i * 2.5 - 1.5, k + i * 2.5 - 0.2, i !== 5, 'Bash git merge agent/impl-' + i);
  t0('test', 104, 106.5, true, 'Bash npm test'); t0('test', 108.5, 112.2, false, 'Bash npm test');
  t0('test', 124, 128, false, 'Bash npm test');
  const fx = th('T11', 'fixer', 'T0', B + 129, B + 142, { agent_type: 'fixer' });
  forks.push({ id: 'FT11', parent: 'T0', child: 'T11', t: B + 129, join_t: B + 142 });
  t0('agent', 128.5, 129, true, 'Agent fixer');
  slices.push(...genThread('T11', B + 129, B + 142, r, 's'));
  t0('test', 143, 147, true, 'Bash npm test');
  threads[0].end = null; // main never ends within script (state computed)
  // tests
  for (const s of slices) if (s.kind === 'test') tests.push({ id: 'test:' + s.id, thread: s.thread, t: s.start, end: s.end, ok: s.ok, summary: s.ok ? '41 passed' : '41 passed, 2 failed' });
  // contention on a shared file: T2, T5, T7
  const holders = [['T2', 30], ['T5', 33], ['T7', 41]].map(([t, f]) => ({ thread: t, from: B + f, to: B + 100 + Number(t[1]) * 2.5 }));
  contention.push({ id: 'file:src/api/client.ts', path: 'src/api/client.ts', holders, conflict: true });
  const groups = [{ id: 'G1', parent: 'T0', label: 'general-purpose ×9', members: ['T1', 'T2', 'T3', 'T4', 'T5', 'T6', 'T7', 'T8', 'T9'] }];
  return { threads, slices, forks, merges, tests, worktrees, contention, groups, end: B + 150 };
}

function thState(sc, th, t, openBy, childOpen) {
  if (th.end != null && th.end <= t) return th.failed ? 'failed' : 'done';
  if (th.id === 'T5' && t > B + 60) return 'blocked';
  if (openBy.has(th.id)) return 'running';
  return childOpen.has(th.id) ? 'joining' : 'running';
}

export function createFake({ speed = 2, startAt = 62 } = {}) {
  const sc = buildScript();
  const info = (t) => ({ id: 'fake-session', cwd: '/repo', repo: 'agent-tree-demo', started: B, last: t, title: 'Implement the nine feature branches in parallel and merge them', live: true });
  const state = (t) => {
    const openBy = new Set(), childOpen = new Set();
    const slices = [];
    for (const s of sc.slices) if (s.start <= t) { const closed = s.end != null && s.end <= t; if (!closed) openBy.add(s.thread); slices.push(closed ? s : { ...s, end: null, ok: null }); }
    const forks = sc.forks.filter(f => f.t <= t).map(f => { if (f.join_t > t) childOpen.add(f.parent); return f.join_t <= t ? f : { ...f, join_t: null }; });
    const threads = sc.threads.filter(x => x.start <= t).map(x => { const { failed, ...o } = x; return { ...o, end: x.end != null && x.end <= t ? x.end : null, state: thState(sc, x, t, openBy, childOpen) }; });
    const g = sc.groups.map(x => ({ ...x, members: x.members.filter(m => sc.threads.find(y => y.id === m).start <= t) })).filter(x => x.members.length >= 3);
    const inG = new Set(g.flatMap(x => x.members));
    for (const x of threads) if (x.group && !inG.has(x.id)) x.group = null;
    const merges = sc.merges.filter(m => m.queued_t <= t).map(m => ({ ...m, rebase_t: m.rebase_t != null && m.rebase_t <= t ? m.rebase_t : null, merged_t: m.merged_t <= t ? m.merged_t : null, conflict: m.conflict && t >= B + 108 }));
    const tests = sc.tests.filter(x => x.t <= t).map(x => x.end <= t ? x : { ...x, end: null, ok: null, summary: 'npm test' });
    const files = sc.contention.map(c => ({ ...c, holders: c.holders.filter(h => h.from <= t).map(h => ({ ...h, to: h.to <= t ? h.to : null })) })).filter(c => c.holders.length >= 2);
    const worktrees = sc.worktrees.filter(w => w.created <= t);
    return { threads, slices, forks, groups: g, merges, tests, files, worktrees };
  };
  const snapshot = (t = B + startAt) => ({ session: info(t), now: t, ...state(t) });
  function deltas(cb, intervalMs = 100) {
    let t = B + startAt, seq = 0; const cache = new Map();
    const prime = snapshot(t); for (const k of ['threads', 'slices', 'forks', 'groups', 'merges', 'tests', 'files', 'worktrees']) for (const e of prime[k]) cache.set(k + e.id, JSON.stringify(e));
    const h = setInterval(() => {
      t = Math.min(t + speed * intervalMs / 1000, sc.end); const st = state(t);
      const d = { seq: ++seq, now: t, session: info(t), threads: [], slices: [], forks: [], groups: [], merges: [], tests: [], files: [], worktrees: [] };
      for (const k of Object.keys(d)) if (Array.isArray(d[k])) for (const e of st[k]) { const j = JSON.stringify(e); if (cache.get(k + e.id) !== j) { cache.set(k + e.id, j); d[k].push(e); } }
      cb(d); if (t >= sc.end) clearInterval(h);
    }, intervalMs);
    return () => clearInterval(h);
  }
  return { snapshot, deltas, base: B };
}

// Large static snapshot for perf: nThreads threads x slicesPer slices, all closed except a few.
export function bigSnapshot(nThreads = 100, slicesPer = 500) {
  const r = rng(3), now = B + 600, threads = [], slices = [], forks = [];
  threads.push({ id: 'T0', agent_id: null, agent_type: null, label: 'main', parent: null, group: null, worktree: null, branch: null, start: B, end: null, state: 'running' });
  for (let i = 1; i <= nThreads; i++) {
    const id = 'T' + i, st = B + i * 0.5, en = now - r() * 20;
    threads.push({ id, agent_id: 'a' + id, agent_type: 'general-purpose', label: 'impl-' + i, parent: i > 50 && i % 5 === 0 ? 'T' + (i - 50) : 'T0', group: null, worktree: null, branch: null, start: st, end: i % 7 ? null : en, state: i % 7 ? 'running' : 'done' });
    forks.push({ id: 'F' + id, parent: threads[threads.length - 1].parent, child: id, t: st, join_t: null });
    const span = (now - st) / slicesPer;
    for (let j = 0; j < slicesPer; j++) {
      const a = st + j * span + r() * span * 0.2, kind = KINDS[Math.floor(r() * KINDS.length)];
      slices.push(mkSlice(`${id}:${j}`, id, kind, a, a + span * (0.1 + r() * 0.6), r));
    }
  }
  return { session: { id: 'perf', cwd: '/repo', repo: null, started: B, last: now, title: 'perf', live: false }, now, threads, slices, forks, groups: [], merges: [], tests: [], files: [], worktrees: [] };
}
