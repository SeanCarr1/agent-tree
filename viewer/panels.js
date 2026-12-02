/* agent-tree viewer panels (T7): fork/join arrows, join-wait + blocked hatching, merge bus, mutex lanes,
 * utilization strip, right-rail cards (NOW, DETAILS, FORK/JOIN, LOCK CONTENTION, TESTS, SCHEDULER, LEGEND).
 * installPanels(app) registers everything through T6's extension points (see app.js header). */
const C = { grid: '#2a231b', line: '#3a3128', text: '#e8dcc8', muted: '#a89a85', main: '#f2a65a', done: '#6e9e7c', failed: '#f08a8a', blocked: '#f0a35a', running: '#7fb8f0', joining: '#e0c36a', ink: '#17130f', panel: '#1f1a14', rebase: '#b99be0' };
const MAX_MROWS = 6;
const HDR = 20, MROW = 15, FROW = 14, UTIL_H = 80;
const REBASE_SPAN = 3, REBASE_CONFLICT_SPAN = 8; // s; rebase_t is a point event, so its bar length is a display convention

const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const fmtD = d => d < 1 ? Math.round(d * 1000) + ' ms' : d < 60 ? d.toFixed(1) + ' s' : Math.floor(d / 60) + 'm ' + Math.round(d % 60) + 's';
const clock = t => { t = Math.max(0, t); const m = Math.floor(t / 60), s = Math.floor(t % 60); return m + ':' + String(s).padStart(2, '0'); };
const pats = new Map();
function hatch(ctx, color) {
  let p = pats.get(color); if (p) return p;
  const c = document.createElement('canvas'); c.width = c.height = 8; const g = c.getContext('2d');
  g.strokeStyle = color; g.lineWidth = 1.5; g.beginPath(); g.moveTo(-2, 10); g.lineTo(10, -2); g.moveTo(-2, 6); g.lineTo(6, -2); g.moveTo(2, 10); g.lineTo(10, 2); g.stroke();
  p = ctx.createPattern(c, 'repeat'); pats.set(color, p); return p;
}
const union = iv => { iv.sort((a, b) => a[0] - b[0]); const o = []; for (const v of iv) { const l = o[o.length - 1]; if (l && v[0] <= l[1]) l[1] = Math.max(l[1], v[1]); else o.push([v[0], v[1]]); } return o; };

/** Derived per-data-version caches: T0 join-wait, blocked intervals, merge stages, mutex schedules, utilization step function. */
function mergeStages(app, m, used) {
  if (m.queued_t == null) return null;
  const end = m.merged_t ?? app.now, st = [];
  let tr = null;
  for (const x of app.d.tests.values()) if ((x.thread === m.thread || x.thread === 'T0') && !used.has(x.id) && x.t >= (m.rebase_t ?? m.queued_t) && (x.end ?? x.t) <= end && (!tr || x.t > tr.t)) tr = x;
  if (tr && m.merged_t != null) used.add(tr.id); else tr = null;
  const tS = tr ? tr.t : null;
  let rbEnd = null;
  if (m.rebase_t != null) rbEnd = Math.min(m.rebase_t + (m.conflict ? REBASE_CONFLICT_SPAN : REBASE_SPAN), tS ?? end, end);
  const qEnd = m.rebase_t ?? tS ?? end;
  st.push({ k: 'queued', a: m.queued_t, b: Math.max(m.queued_t, qEnd) });
  if (m.rebase_t != null) st.push({ k: 'rebase', a: m.rebase_t, b: Math.max(m.rebase_t, rbEnd), conflict: m.conflict });
  if (tr) st.push({ k: 'test', a: tr.t, b: tr.end ?? app.now, ok: tr.ok, tr });
  return st;
}
function buildDerived(app) {
  const D = { join0: [], blocked: new Map(), merges: [], mutex: [], T: [], R: [], J: [], B: [], peak: 1 };
  const now = app.now;
  // join wait: spans where T0 has forked children still running
  const kids = new Map();
  for (const f of app.d.forks.values()) { let a = kids.get(f.parent); if (!a) kids.set(f.parent, a = []); a.push([f.t, f.join_t ?? now]); }
  D.join0 = union((kids.get('T0') || []).map(v => v.slice()));
  // mutex schedules: serial lock: later holders wait for the previous release
  for (const f of [...app.d.files.values()].sort((a, b) => (a.holders[0]?.from ?? 0) - (b.holders[0]?.from ?? 0))) {
    const hs = [...f.holders].sort((a, b) => (a.to ?? Infinity) - (b.to ?? Infinity) || a.from - b.from), segs = []; let rel = -Infinity, prevIdx = -1;
    hs.forEach((h, i) => {
      const acq = Math.max(h.from, rel), end = h.to ?? now;
      if (acq > h.from) segs.push({ k: 'wait', i, thread: h.thread, a: h.from, b: Math.min(acq, now) });
      segs.push({ k: 'hold', i, thread: h.thread, a: Math.min(acq, now), b: Math.max(end, Math.min(acq, now)), open: h.to == null, link: prevIdx >= 0 && acq > h.from });
      rel = h.to ?? Infinity; prevIdx = i;
    });
    D.mutex.push({ f, hs, segs, h: HDR - 6 + hs.length * FROW });
    // blocked intervals: only the waiting segments of the lock schedule above
    for (const sg of segs) if (sg.k === 'wait' && sg.b > sg.a) { let a = D.blocked.get(sg.thread); if (!a) D.blocked.set(sg.thread, a = []); a.push([sg.a, sg.b]); }
  }
  const used = new Set();
  D.merges = [...app.d.merges.values()].filter(m => m.queued_t != null).sort((a, b) => (a.merged_t ?? Infinity) - (b.merged_t ?? Infinity) || a.queued_t - b.queued_t)
    .map(m => ({ m, st: mergeStages(app, m, used) })).sort((a, b) => a.m.queued_t - b.m.queued_t);
  // pack merges into rows greedily by start; cap at MAX_MROWS (overflow draws into the last row)
  { const ends = [], gap = Math.max(.5, (now - app.sessionStart) * .01);
    for (const e of D.merges) {
      e.a = Math.min(e.m.queued_t, ...(e.st || []).map(s => s.a)); e.b = Math.max(e.m.merged_t ?? now, ...(e.st || []).map(s => s.b));
      let r = ends.findIndex(x => x + gap <= e.a); if (r < 0) r = ends.length < MAX_MROWS ? ends.length : MAX_MROWS - 1; if (r === ends.length) ends.push(-Infinity);
      ends[r] = Math.max(ends[r], e.b); e.row = r;
    }
    D.mrows = ends.length; }
  // utilization: a thread counts from start to end: blocked (lock wait) > joining (unfinished children) > running swept into a global step function
  const gt = [], gc = [], gd = [];
  for (const th of app.d.threads.values()) {
    const lists = [[[th.start, th.end ?? now]], union((kids.get(th.id) || []).map(v => v.slice())), union((D.blocked.get(th.id) || []).map(v => v.slice()))], ev = [];
    lists.forEach((l, w) => { for (const v of l) { ev.push([v[0], w, 1]); ev.push([v[1], w, -1]); } });
    ev.sort((a, b) => a[0] - b[0]); const cnt = [0, 0, 0]; let cur = -1;
    for (const e of ev) {
      cnt[e[1]] += e[2]; const ns = cnt[0] <= 0 ? -1 : cnt[2] > 0 ? 2 : cnt[1] > 0 ? 1 : 0;
      if (ns !== cur) { if (cur >= 0) { gt.push(e[0]); gc.push(cur); gd.push(-1); } if (ns >= 0) { gt.push(e[0]); gc.push(ns); gd.push(1); } cur = ns; }
    }
  }
  const idx = gt.map((_, i) => i).sort((a, b) => gt[a] - gt[b]); let r = 0, j = 0, b = 0;
  for (const i of idx) {
    if (gc[i] === 0) r += gd[i]; else if (gc[i] === 1) j += gd[i]; else b += gd[i];
    D.T.push(gt[i]); D.R.push(r); D.J.push(j); D.B.push(b); if (r + j + b > D.peak) D.peak = r + j + b;
  }
  return D;
}

export function installPanels(app) {
  let ver = 0, D = null, builtVer = -1, builtAt = 0, pend = 0;
  const derived = () => {
    if (builtVer === ver && D) return D;
    const t = performance.now();
    if (D && t - builtAt < 250) { if (!pend) pend = setTimeout(() => { pend = 0; app.requestDraw(); }, 260); return D; }
    D = buildDerived(app); builtVer = ver; builtAt = t; app.invalidate(); return D;
  };
  app.panelDerived = derived;
  app.on('data', () => { ver++; schedule(); app.requestDraw(); });
  // ---------- MERGE BUS ----------
  const mergeH = () => { const d = derived(); return d.merges.length ? HDR + d.mrows * MROW + 4 : 0; };
  const label = (ctx, y, h, title, sub) => {
    ctx.fillStyle = C.main; ctx.font = 'bold 10px ui-monospace, monospace'; ctx.fillText(title, 12, y + HDR / 2); ctx.font = '10px ui-monospace, monospace';
    ctx.fillStyle = C.muted; ctx.textAlign = 'right'; ctx.fillText(sub, app.LEFT - 8, y + HDR / 2); ctx.textAlign = 'left';
    ctx.fillStyle = C.line; ctx.fillRect(0, y + h - 1, app.LEFT, 1);
  };
  const band = (ctx, y, h) => { ctx.fillStyle = 'rgba(232,220,200,.025)'; ctx.fillRect(app.X0, y, app.X1 - app.X0, h); ctx.fillStyle = C.line; ctx.fillRect(app.X0, y + h - 1, app.X1 - app.X0, 1); };
  const bar = (ctx, a, b, y, h, col, alpha = 1) => {
    const x0 = Math.max(app.xOf(a), app.X0 - 1), x1 = Math.min(app.xOf(b), app.X1 + 1); if (x1 < app.X0 || x0 > app.X1) return null;
    ctx.globalAlpha = alpha; ctx.fillStyle = col; ctx.fillRect(x0, y, Math.max(1, x1 - x0), h); ctx.globalAlpha = 1; return [x0, x1];
  };
  const txt = (ctx, s, x0, x1, yc, col) => { const n = Math.floor((x1 - x0 - 6) / app.charW); if (n >= 2) { ctx.fillStyle = col; ctx.fillText(s.length > n ? s.slice(0, n - 1) + '…' : s, x0 + 3, yc); } };
  app.addLane({
    id: 'merge-bus', order: 150, height: mergeH,
    drawLabel(a, ctx, y, h) {
      const ms = derived().merges, q = ms.filter(x => x.m.merged_t == null).length;
      ctx.fillStyle = C.main; ctx.font = 'bold 10px ui-monospace, monospace'; ctx.fillText('MERGE BUS', 12, y + HDR / 2); ctx.font = '10px ui-monospace, monospace';
      ctx.fillStyle = C.muted; ctx.fillText((ms.length - q) + ' merged · ' + q + ' queued', 12, y + HDR + 8); ctx.fillStyle = C.line; ctx.fillRect(0, y + h - 1, a.LEFT, 1);
    },
    draw(a, ctx, y, h) {
      band(ctx, y, h); const d = derived();
      d.merges.forEach(({ m, st, row, a: ea, b: eb }) => {
        const ry = y + HDR + row * MROW, bh = MROW - 4, yb = ry + 2, yc = ry + MROW / 2, sel = a.selected && a.selected.id === m.id;
        if (sel) { ctx.fillStyle = 'rgba(232,220,200,.12)'; const x0 = Math.max(a.xOf(ea) - 3, a.X0), x1 = Math.min(a.xOf(eb) + 7, a.X1); if (x1 > x0) ctx.fillRect(x0, ry, x1 - x0, MROW); }
        const short = m.branch.replace(/^(agent\/)?worktree-/, '').replace(/^agent\//, ''), widest = (st || []).reduce((w, s) => !w || s.b - s.a > w.b - w.a ? s : w, null);
        for (const s of st || []) {
          const col = s.k === 'queued' ? C.muted : s.k === 'rebase' ? (s.conflict ? C.blocked : C.rebase) : s.ok === false ? C.failed : C.joining;
          const r = bar(ctx, s.a, s.b, yb, bh, col, s.k === 'queued' ? .45 : .9);
          if (r) { if (s.k === 'rebase' && s.conflict) { ctx.fillStyle = hatch(ctx, '#17130f'); ctx.globalAlpha = .35; ctx.fillRect(r[0], yb, r[1] - r[0], bh); ctx.globalAlpha = 1; }
            if (s === widest && r[1] - r[0] - 6 >= short.length * a.charW) { ctx.fillStyle = C.ink; ctx.fillText(short, r[0] + 3, yc + .5); }
            else txt(ctx, s.k === 'queued' ? 'queued' : s.k === 'rebase' ? (s.conflict ? 'rebase ⚠ conflict' : 'rebase') : 'test' + (s.ok === false ? ' ✗' : s.ok ? ' ✓' : ''), r[0], r[1], yc + .5, C.ink); }
        }
        if (m.merged_t != null) { const x = a.xOf(m.merged_t); ctx.fillStyle = C.done; ctx.beginPath(); ctx.moveTo(x, yc - 6); ctx.lineTo(x + 5, yc); ctx.lineTo(x, yc + 6); ctx.lineTo(x - 5, yc); ctx.fill(); }
        else if (m.conflict) { ctx.fillStyle = C.blocked; ctx.fillText('⚠', Math.min(a.xOf(a.now) + 4, a.X1 - 12), yc); }
      });
    },
    hit(a, x, y, rel) {
      if (x < a.LEFT) return null;
      const i = Math.floor((rel - HDR) / MROW), tt = a.tOf(x), pad = 6 / Math.max(1e-9, a.xOf(1) - a.xOf(0));
      const e = derived().merges.find(q => q.row === i && tt >= q.a - pad && tt <= q.b + pad); if (!e) return null; const m = e.m;
      const stg = x > a.LEFT ? (e.st || []).find(s => { const t = a.tOf(x); return t >= s.a && t <= s.b; }) : null;
      return { type: 'merge', id: m.id, item: m, tip: `${m.branch}${m.thread ? ' · ' + m.thread : ''}\n${m.merged_t != null ? 'merged +' + clock(m.merged_t - a.sessionStart) : 'waiting in queue'}${m.conflict ? '\nCONFLICT' : ''}${stg ? '\nstage: ' + stg.k + (stg.k === 'test' ? (stg.ok === false ? ' (failed)' : stg.ok ? ' (passed)' : ' (running)') : '') + ' · ' + fmtD(stg.b - stg.a) : ''}` };
    }
  });
  // ---------- MUTEX lanes ----------
  const mutexH = () => derived().mutex.reduce((s, m) => s + m.h, 0);
  const holdsOf = (D) => D.mutex;
  app.addLane({
    id: 'mutex', order: 200, height: mutexH,
    drawLabel(a, ctx, y, h) {
      let yy = y; for (const mx of derived().mutex) {
        ctx.fillStyle = C.main; ctx.font = 'bold 10px ui-monospace, monospace'; ctx.fillText('MUTEX', 12, yy + 10); ctx.font = '10px ui-monospace, monospace';
        const sel = a.selected && a.selected.id === mx.f.id; ctx.fillStyle = sel ? '#fff' : C.text; const n = Math.floor((a.LEFT - 70) / a.charW), p = mx.f.path;
        ctx.fillText(p.length > n ? '…' + p.slice(p.length - n + 1) : p, 56, yy + 10);
        if (mx.f.conflict) { ctx.fillStyle = C.blocked; ctx.fillText('⚠ conflict', 12, yy + 24); }
        ctx.fillStyle = C.line; ctx.fillRect(0, yy + mx.h - 1, a.LEFT, 1); yy += mx.h;
      }
    },
    draw(a, ctx, y) {
      let yy = y; for (const mx of derived().mutex) {
        band(ctx, yy, mx.h); const rowY = i => yy + 3 + i * FROW, pos = new Map();
        for (const s of mx.segs) {
          const ry = rowY(s.i), bh = FROW - 3, k = s.k === 'hold';
          const r = bar(ctx, s.a, s.b, ry, bh, k ? C.running : C.blocked, k ? .85 : .25);
          if (!k && r) { ctx.fillStyle = hatch(ctx, C.blocked); ctx.fillRect(r[0], ry, r[1] - r[0], bh); }
          if (r) txt(ctx, s.thread + (k ? ' holds' : ' waits'), r[0], r[1], ry + bh / 2 + .5, k ? C.ink : C.text);
          if (k && !s.open) pos.set(s.i, s);
          if (k && s.link) { // release → acquire link
            const prev = [...mx.segs].reverse().find(q => q.k === 'hold' && q.i < s.i), x = a.xOf(s.a);
            if (prev) { ctx.strokeStyle = C.text; ctx.globalAlpha = .7; ctx.beginPath(); ctx.moveTo(x + .5, rowY(prev.i) + (FROW - 3) / 2); ctx.lineTo(x + .5, ry + 2); ctx.stroke(); ctx.globalAlpha = 1; ctx.fillStyle = C.text; ctx.beginPath(); ctx.moveTo(x - 3, ry); ctx.lineTo(x + 4, ry); ctx.lineTo(x + .5, ry + 4); ctx.fill(); }
          }
        }
        if (mx.f.conflict && mx.hs.length > 1) { const x = a.xOf(mx.hs[1].from); ctx.fillStyle = C.failed; ctx.font = 'bold 11px ui-monospace, monospace'; ctx.fillText('✕', x - 4, yy + 8); ctx.font = '10px ui-monospace, monospace'; }
        yy += mx.h;
      }
    },
    hit(a, x, y, rel) {
      let yy = 0; for (const mx of derived().mutex) { if (rel < yy + mx.h) { const f = mx.f; return { type: 'file', id: f.id, item: f, tip: `${f.path}\n${f.holders.map(h => h.thread + (h.to == null ? ' (unmerged)' : ' → merged +' + clock(h.to - a.sessionStart))).join('\n')}${f.conflict ? '\nCONFLICT' : ''}` }; } yy += mx.h; } return null;
    }
  });
  // ---------- ACTIVE THREADS strip ----------
  app.addLane({
    id: 'util', order: 900, dock: 'bottom', height: () => UTIL_H,
    drawLabel(a, ctx, y, h) {
      ctx.fillStyle = C.main; ctx.font = 'bold 10px ui-monospace, monospace'; ctx.fillText('ACTIVE THREADS', 12, y + 12); ctx.font = '10px ui-monospace, monospace';
      const d = derived(); ctx.fillStyle = C.muted; ctx.fillText('peak ' + d.peak, 12, y + 26);
      [['running', C.running], ['joining', C.joining], ['blocked', C.blocked]].forEach(([n, c], i) => { ctx.fillStyle = c; ctx.fillRect(12, y + 38 + i * 11, 8, 7); ctx.fillStyle = C.muted; ctx.fillText(n, 26, y + 42 + i * 11); });
    },
    draw(a, ctx, y, h) {
      ctx.fillStyle = C.panel; ctx.fillRect(a.X0, y, a.X1 - a.X0, h); ctx.fillStyle = C.line; ctx.fillRect(a.X0, y, a.X1 - a.X0, 1);
      const d = derived(), T = d.T, n = T.length, base = y + h - 3, sc = (h - 10) / d.peak, step = 3;
      ctx.strokeStyle = C.grid; ctx.beginPath(); for (const f of [.5, 1]) { const yy = Math.round(base - d.peak * f * sc) + .5; ctx.moveTo(a.X0, yy); ctx.lineTo(a.X1, yy); } ctx.stroke();
      if (!n) return;
      let lo = 0, hi = n; const t0 = a.tOf(a.X0); while (lo < hi) { const m = (lo + hi) >> 1; if (T[m] <= t0) lo = m + 1; else hi = m; } let i = lo - 1;
      const cols = [[d.R, C.running], [d.J, C.joining], [d.B, C.blocked]];
      for (let x = a.X0; x < a.X1; x += step) {
        const t = a.tOf(x); while (i + 1 < n && T[i + 1] <= t) i++; if (i < 0 || t > a.now) continue;
        let top = base;
        for (const [arr, col] of cols) { const hh = arr[i] * sc; if (hh > 0) { ctx.fillStyle = col; ctx.globalAlpha = .85; ctx.fillRect(x, top - hh, step, hh); top -= hh; } }
      }
      ctx.globalAlpha = 1;
    },
    hit(a, x) { if (x < a.LEFT) return null; const d = derived(), t = a.tOf(x); let k = -1; for (let i = 0; i < d.T.length && d.T[i] <= t; i++) k = i; return k < 0 ? null : { type: 'util', id: 'util', item: null, tip: `+${clock(t - a.sessionStart)}\nrunning ${d.R[k]} · joining ${d.J[k]} · blocked ${d.B[k]}` }; }
  });
  // ---------- overlays: join wait, blocked hatching, fork/join arrows ----------
  app.overlays.push((a, ctx) => {
    const d = derived(), b0 = a.threadBox('T0');
    if (b0) for (const [s, e] of d.join0) {
      const x0 = Math.max(a.xOf(s), a.X0), x1 = Math.min(a.xOf(e), a.X1); if (x1 <= x0) continue;
      ctx.fillStyle = hatch(ctx, C.joining); ctx.globalAlpha = .3; ctx.fillRect(x0, b0.y, x1 - x0, b0.h - 1); ctx.globalAlpha = 1;
      if (x1 - x0 > 60) { ctx.fillStyle = C.joining; ctx.globalAlpha = .9; ctx.fillText('join wait', x0 + 4, b0.y + b0.h - 7); ctx.globalAlpha = 1; }
    }
    for (const [tid, ivs] of d.blocked) { const bx = a.threadBox(tid); if (!bx) continue; for (const [s, e] of ivs) { const x0 = Math.max(a.xOf(s), a.X0), x1 = Math.min(a.xOf(e), a.X1); if (x1 > x0) { ctx.fillStyle = hatch(ctx, C.blocked); ctx.globalAlpha = .45; ctx.fillRect(x0, bx.y, x1 - x0, bx.h - 1); ctx.globalAlpha = 1; } } }
    ctx.lineWidth = 1;
    for (const f of a.d.forks.values()) {
      const pb = a.threadBox(f.parent), cb = a.threadBox(f.child); if (!pb || !cb || pb.y === cb.y) continue;
      const xf = Math.round(a.xOf(f.t)) + .5, py = pb.y + pb.h / 2, cy = cb.y + cb.h / 2, up = cy < py;
      if (xf >= a.X0 - 4 && xf <= a.X1 + 4) { ctx.strokeStyle = C.main; ctx.globalAlpha = .55; ctx.beginPath(); ctx.moveTo(xf, py); ctx.lineTo(xf, cy); ctx.stroke(); ctx.globalAlpha = 1; ctx.fillStyle = C.main; ctx.beginPath(); ctx.moveTo(xf - 3, cy + (up ? 4 : -4)); ctx.lineTo(xf + 3, cy + (up ? 4 : -4)); ctx.lineTo(xf, cy); ctx.fill(); }
      if (f.join_t != null) {
        const xj = Math.round(a.xOf(f.join_t)) + .5; if (xj < a.X0 - 4 || xj > a.X1 + 4) continue;
        ctx.strokeStyle = C.done; ctx.globalAlpha = .6; ctx.beginPath(); ctx.moveTo(xj, cy); ctx.lineTo(xj, py); ctx.stroke(); ctx.globalAlpha = 1;
        ctx.fillStyle = C.done; ctx.beginPath(); ctx.moveTo(xj - 3, py + (up ? 5 : -5)); ctx.lineTo(xj + 3, py + (up ? 5 : -5)); ctx.lineTo(xj, py + (up ? 1 : -1)); ctx.fill();
        ctx.fillRect(xj - 1, pb.y + 1, 3, pb.h - 3); // merge tick on the parent track
      }
    }
  });
  // ---------- right rail ----------
  const mk = (id, title) => { const c = document.createElement('div'); c.className = 'card'; c.id = 'card-' + id; c.innerHTML = `<h3>${title}</h3><div class="body"></div>`; app.rail.appendChild(c); return { c, body: c.lastChild, last: '' }; };
  const cards = { now: mk('now', 'NOW'), det: mk('details', 'DETAILS'), fj: mk('forkjoin', 'FORK / JOIN'), lock: mk('lock', 'LOCK CONTENTION'), tests: mk('tests', 'TESTS'), sched: mk('sched', 'SCHEDULER'), legend: mk('legend', 'LEGEND') };
  const set = (c, h) => { if (h !== c.last) { c.last = h; c.body.innerHTML = h; } };
  const kv = (k, v, cls = '') => `<div class="kv"><span>${k}</span><b class="${cls}">${v}</b></div>`;
  const ctr = new Map();
  const select = (type, id) => { const it = type === 'thread' ? app.d.threads.get(id) : null; if (it) app.select({ type, id, item: it }); };
  app.rail.addEventListener('click', e => { const t = e.target.closest('[data-tid]'); if (t) select('thread', t.dataset.tid); });
  app.rail.addEventListener('keydown', e => { if (e.key === 'Enter') { const t = e.target.closest('[data-tid]'); if (t) select('thread', t.dataset.tid); } });
  const tlink = (tid, inner) => `<span class="lnk" tabindex="0" role="button" data-tid="${esc(tid)}">${inner}</span>`;
  function update() {
    const dd = app.d, now = app.now, st = { running: 0, joining: 0, blocked: 0, done: 0, failed: 0 };
    for (const t of dd.threads.values()) st[t.state] = (st[t.state] || 0) + 1;
    const live = app.session && app.session.live;
    set(cards.now, kv('elapsed', clock(now - app.sessionStart), 'big') + kv('state', live ? 'live' : 'idle', live ? 'ok' : '') +
      `<div class="chips">${['running', 'joining', 'blocked', 'done', 'failed'].map(s => `<span class="chip s-${s}"><i></i>${st[s]} ${s}</span>`).join('')}</div>`);
    let nj = 0, sum = 0, mx = 0, open = 0;
    for (const f of dd.forks.values()) if (f.join_t != null) { nj++; const x = f.join_t - f.t; sum += x; if (x > mx) mx = x; } else open++;
    set(cards.fj, kv('forks', dd.forks.size) + kv('joined', nj + ' / ' + dd.forks.size, nj ? 'ok' : '') + kv('avg duration', nj ? fmtD(sum / nj) : '–') + kv('longest', nj ? fmtD(mx) : '–') + kv('still running', open));
    const fl = [...dd.files.values()];
    set(cards.lock, fl.length ? kv('contended files', fl.length) + kv('conflicts', fl.filter(f => f.conflict).length, fl.some(f => f.conflict) ? 'bad' : '') +
      fl.map(f => `<div class="row" title="${esc(f.path)}"><span class="${f.conflict ? 'bad' : ''}">${f.conflict ? '⚠ ' : ''}${esc(f.path.split('/').slice(-2).join('/'))}</span><span class="mut">${f.holders.map(h => h.thread).join(' ')}</span></div>`).join('') : '<div class="mut">no contention</div>');
    const ts = [...dd.tests.values()].sort((a, b) => b.t - a.t); let p = 0, fa = 0, ru = 0;
    for (const t of ts) { if (t.ok === false) fa++; else if (t.end == null && t.ok == null) ru++; else p++; }
    set(cards.tests, ts.length ? kv('runs', ts.length) + kv('passed', p, 'ok') + kv('failed', fa, fa ? 'bad' : '') + (ru ? kv('running', ru) : '') +
      ts.slice(0, 5).map(t => `<div class="row"><span class="${t.ok === false ? 'bad' : t.ok ? 'ok' : ''}">${t.ok === false ? '✗' : t.ok ? '✓' : '…'} ${esc(t.thread)}</span><span class="mut" title="${esc(t.summary)}">${esc(t.summary.slice(0, 22))}</span></div>`).join('') : '<div class="mut">no test runs</div>');
    // scheduler: worktrees as cores
    const wts = [...dd.worktrees.values()].sort((a, b) => a.created - b.created);
    const cores = wts.map(w => {
      const th = w.thread && dd.threads.get(w.thread), rec = th && app.rec.get(th.id); let busy = 0;
      if (th) { const life = Math.max(.001, (th.end ?? now) - th.start); let s = 0; if (rec) for (const x of rec.items) s += Math.max(0, (x.end ?? now) - x.start); busy = Math.min(1, s / life); }
      const gone = w.removed != null, occ = th ? (th.state === 'done' || th.state === 'failed' ? 'idle' : th.state) : 'idle';
      return `<div class="core${gone ? ' gone' : ''}"><div class="row"><span>${esc(w.name)}</span>${th ? tlink(th.id, esc(th.id) + ' <span class="mut">' + esc(th.label.slice(0, 14)) + '</span>') : '<span class="mut">free</span>'}</div><div class="bar" title="busy ${Math.round(busy * 100)}%"><i class="s-${occ}" style="width:${Math.round(busy * 100)}%"></i></div></div>`;
    }).join('');
    const q = [...dd.merges.values()].filter(m => m.queued_t != null && m.merged_t == null).sort((a, b) => a.queued_t - b.queued_t);
    set(cards.sched, `<div class="sub">CORES · worktrees (${wts.filter(w => w.removed == null).length})</div>${cores || '<div class="mut">no worktrees</div>'}<div class="sub">RUN QUEUE · unmerged (${q.length})</div>` +
      (q.map((m, i) => `<div class="row"><span>${i + 1}. ${esc(m.branch.replace(/^agent\//, ''))}</span><span class="${m.conflict ? 'bad' : 'mut'}">${m.conflict ? '⚠ conflict' : m.rebase_t != null ? 'rebasing' : 'wait ' + fmtD(now - m.queued_t)}</span></div>`).join('') || '<div class="mut">queue empty</div>'));
  }
  let timer = 0; const schedule = () => { if (!timer) timer = setTimeout(() => { timer = 0; update(); }, 150); };
  // legend (static)
  set(cards.legend, `<div class="legend">${Object.entries(app.kindColor).filter(([k]) => k !== 'test').map(([k, c]) => `<span><i style="background:${c}"></i>${k}</span>`).join('')}<span><i style="background:${app.kindColor.test}"></i>test ✓/✗</span></div><div class="legend">${Object.entries(app.stateColor).map(([k, c]) => `<span><i class="dot" style="background:${c}"></i>${k}</span>`).join('')}</div>` +
    `<div class="legend"><span><i class="hat"></i>join wait / blocked</span><span><i style="background:${C.rebase}"></i>rebase</span><span><i style="background:${C.blocked}"></i>conflict</span><span><i style="background:${C.failed}"></i>failed test</span><span><i class="dia"></i>merged</span><span>↓ fork · ↑ join</span></div>`);
  // details
  const val = (v, depth) => {
    if (v === null || typeof v !== 'object') { const s = typeof v === 'string' ? v : String(v); if (typeof v === 'string' && (s.includes('\n') || s.length > 60)) { const p = document.createElement('pre'); p.textContent = s.length > 1500 ? s.slice(0, 1500) + '\n… (' + s.length + ' chars)' : s; return p; } const sp = document.createElement('span'); sp.className = typeof v === 'string' ? 'jstr' : 'jnum'; sp.textContent = typeof v === 'string' ? s : s; return sp; }
    const box = document.createElement('div'); box.className = 'jobj'; const ent = Array.isArray(v) ? v.map((x, i) => [i, x]) : Object.entries(v);
    ent.slice(0, 40).forEach(([k, x]) => { const r = document.createElement('div'); r.className = 'jrow'; const kk = document.createElement('span'); kk.className = 'jkey'; kk.textContent = k; r.append(kk); r.append(depth > 4 ? Object.assign(document.createElement('span'), { textContent: '…' }) : val(x, depth + 1)); box.append(r); });
    if (ent.length > 40) { const m = document.createElement('div'); m.className = 'mut'; m.textContent = `… ${ent.length - 40} more`; box.append(m); }
    return box;
  };
  const showDetails = p => {
    const b = cards.det.body; b.textContent = ''; cards.det.last = '';
    if (!p || !p.item) { b.innerHTML = '<div class="mut">click a slice, thread, merge or file</div>'; return; }
    const it = p.item, rows = [], off = t => t == null ? '–' : '+' + clock(t - app.sessionStart);
    const title = document.createElement('div'); title.className = 'dtitle';
    if (p.type === 'slice') { title.textContent = it.label; rows.push(['thread', it.thread], ['tool', it.tool + ' · ' + it.kind], ['start', off(it.start)], ['duration', fmtD((it.end ?? app.now) - it.start) + (it.end == null ? ' (running)' : '')], ['result', it.ok === false ? 'FAILED' : it.ok ? 'ok' : '…']); }
    else if (p.type === 'thread') { title.textContent = it.id + ' ' + it.label; rows.push(['state', it.state], ['type', it.agent_type || '–'], ['parent', it.parent || '–'], ['branch', it.branch || '–'], ['worktree', it.worktree || '–'], ['start', off(it.start)], ['duration', fmtD((it.end ?? app.now) - it.start)]); }
    else if (p.type === 'merge') { title.textContent = it.branch; rows.push(['thread', it.thread || '–'], ['queued', off(it.queued_t)], ['rebase', off(it.rebase_t)], ['merged', off(it.merged_t)], ['conflict', it.conflict ? 'yes' : 'no']); }
    else if (p.type === 'file') { title.textContent = it.path; rows.push(['conflict', it.conflict ? 'yes' : 'no']); it.holders.forEach(h => rows.push([h.thread, off(h.from) + ' → ' + (h.to == null ? 'unmerged' : off(h.to))])); }
    else { title.textContent = p.type + ' ' + p.id; }
    b.append(title); for (const [k, v] of rows) { const r = document.createElement('div'); r.className = 'kv'; r.innerHTML = `<span>${esc(k)}</span><b>${esc(v)}</b>`; b.append(r); }
    if (p.type === 'group') { const r = document.createElement('div'); r.className = 'kv'; r.innerHTML = `<span>members</span><b>${esc(it.members.join(' '))}</b>`; b.append(r); }
    if (it.detail != null) { const h = document.createElement('div'); h.className = 'sub'; h.textContent = 'DETAIL'; b.append(h, val(it.detail, 0)); }
  };
  app.on('select', showDetails); showDetails(null); update();
}
