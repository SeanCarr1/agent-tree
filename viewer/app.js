/* agent-tree viewer core (T6). Plain ES module, Canvas 2D, no dependencies.
 *
 * EXTENSION POINTS (for T7)
 * -------------------------
 * 1. LANES REGISTRY. The canvas content is a vertical list of lanes (below the fixed time axis):
 *      app.addLane({
 *        id: 'merge-bus', order: 150,        // sort key; core: 't0'=100, 'threads'=300
 *        dock: 'bottom',                     // optional; docked lanes are fixed under the scroll area
 *        height(app) -> px                   // return 0 to hide the lane
 *        draw(app, ctx, y, h)                // plot area (x in [app.X0, app.X1]); clipped to the lane box
 *        drawLabel?(app, ctx, y, h)          // left label column (x in [0, app.LEFT]); clipped
 *        hit?(app, x, y, relY) -> {type,id,item,tip?} | null   // hover/click; x,y are canvas px
 *      });  app.removeLane(id)
 *    Core lanes: 't0' (order 100), 'threads' (order 300). Suggested orders: merge bus 150, mutex 200,
 *    utilization strip 900 with dock:'bottom'. Call app.invalidate() after changing lane heights.
 *    Helpers: app.xOf(t), app.tOf(x), app.view {v0,v1}, app.now, app.kindColor, app.stateColor,
 *    app.d.{threads,slices,forks,groups,merges,tests,files,worktrees} (Maps by id, already merged),
 *    app.sessionStart, app.threadBox(tid) -> {y,h} in canvas px (or null if not visible/collapsed
 *    into a group row; group rows are returned for collapsed members).
 * 2. OVERLAYS: app.overlays.push((app, ctx) => ...) runs after lanes, clipped to the scroll area plot
 *    (fork/join arrows go here; use app.threadBox for endpoints).
 * 3. RIGHT RAIL: DOM container app.rail (#rail-cards). Append cards (div.card) into it.
 * 4. EVENTS: app.on(name, fn). Names: 'select' ({type:'slice'|'thread'|'group'|string, id, item} or null),
 *    'data' (after every snapshot/delta merge; arg: delta or null for snapshot), 'hover' (same shape as select).
 *    The same 'select' is also dispatched as a DOM CustomEvent on the canvas (detail = payload).
 *    app.select(payload) selects programmatically; app.selected is the current one.
 */
import { installPanels } from './panels.js';
export const KIND_COLOR = { read: '#7fb8f0', edit: '#b99be0', bash: '#e0c36a', test: '#e0c36a', search: '#6fc7b8', web: '#8fb3a0', agent: '#f2a65a', other: '#a89a85' };
export const STATE_COLOR = { running: '#7fb8f0', joining: '#e0c36a', blocked: '#f0a35a', done: '#6e9e7c', failed: '#f08a8a' };
const C = { bg: '#17130f', panel: '#1f1a14', line: '#3a3128', grid: '#2a231b', text: '#e8dcc8', muted: '#a89a85', main: '#f2a65a', failed: '#f08a8a', ink: '#17130f' };
const FONT = '"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';
const LEFT = 232, AXIS = 28, ROW = 16, PAD = 3, MAIN_ROWS = 3;
const STEPS = [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800, 3600, 7200];
const ENT = ['threads', 'slices', 'forks', 'groups', 'merges', 'tests', 'files', 'worktrees'];

export class App {
  constructor(canvas, opts = {}) {
    this.cv = canvas; this.ctx = canvas.getContext('2d');
    this.LEFT = LEFT; this.AXIS = AXIS; this.ROW = ROW;
    this.rail = document.getElementById('rail-cards');
    this.tip = document.getElementById('tip');
    this.kindColor = KIND_COLOR; this.stateColor = STATE_COLOR;
    this.d = {}; for (const k of ENT) this.d[k] = new Map();
    this.session = null; this.now = 0; this.sessionStart = 0;
    this.rec = new Map(); this.collapsed = new Set(); this.filter = '';
    this.view = { v0: 0, v1: 10 }; this.follow = true; this.scrollY = 0;
    this.lanes = []; this.overlays = []; this.handlers = {};
    this.selected = null; this.hover = null; this.dirty = true; this.layoutDirty = true; this.treeDirty = true;
    this.stats = { frames: 0, ms: 0 }; this.W = 0; this.H = 0; this.dpr = 1; this.fitted = false;
    this.addLane({ id: 't0', order: 100, height: a => a.t0Height(), draw: (a, c, y, h) => a.drawT0(c, y, h), drawLabel: (a, c, y, h) => a.drawT0Label(c, y, h), hit: (a, x, y, r) => a.hitT0(x, r) });
    this.addLane({ id: 'threads', order: 300, height: a => a.treeH, draw: (a, c, y, h) => a.drawThreads(c, y, h), drawLabel: (a, c, y, h) => a.drawThreadLabels(c, y, h), hit: (a, x, y, r) => a.hitThreads(x, r) });
    this.treeH = 0; this.rows = [];
    this.bind(); this.resize();
    const loop = () => { if (this.dirty || (this.follow && this.followMoved())) this.draw(); requestAnimationFrame(loop); };
    requestAnimationFrame(loop);
  }
  // ---------- registry / events ----------
  addLane(l) { this.lanes = this.lanes.filter(x => x.id !== l.id); this.lanes.push(l); this.lanes.sort((a, b) => a.order - b.order); this.invalidate(); }
  removeLane(id) { this.lanes = this.lanes.filter(x => x.id !== id); this.invalidate(); }
  on(n, f) { (this.handlers[n] ||= []).push(f); }
  emit(n, p) { for (const f of this.handlers[n] || []) f(p); }
  invalidate() { this.layoutDirty = true; this.dirty = true; }
  requestDraw() { this.dirty = true; }
  xOf(t) { return this.X0 + (t - this.view.v0) * this.k; }
  tOf(x) { return this.view.v0 + (x - this.X0) / this.k; }
  // ---------- data ----------
  setSnapshot(s) {
    for (const k of ENT) this.d[k].clear(); this.rec.clear();
    this.merge(s); this.fitted = false; this.fit(); this.emit('data', null);
  }
  applyDelta(dl) { this.merge(dl); this.emit('data', dl); }
  merge(m) {
    if (m.session) this.session = m.session;
    if (m.now > this.now || !this.now) this.now = m.now;
    for (const k of ENT) for (const e of m[k] || []) {
      const map = this.d[k], old = map.get(e.id);
      if (k === 'slices') this.upsertSlice(e, old); else map.set(e.id, e);
      if (k === 'threads' || k === 'groups') this.treeDirty = true;
    }
    const t0 = this.d.threads.get('T0'); this.sessionStart = (this.session && this.session.started) || (t0 && t0.start) || this.now;
    this.layoutDirty = this.dirty = true;
  }
  upsertSlice(e, old) {
    let r = this.rec.get(e.thread); if (!r) this.rec.set(e.thread, r = { items: [], rows: [], nrows: 1, dirty: true, sorted: true });
    if (old) { Object.assign(old, e); } else { const l = r.items[r.items.length - 1]; if (l && e.start < l.start) r.sorted = false; r.items.push(e); this.d.slices.set(e.id, e); }
    r.dirty = true;
  }
  ensureRecs() {
    for (const [tid, r] of this.rec) {
      if (!r.dirty) continue; r.dirty = false;
      if (!r.sorted) { r.items.sort((a, b) => a.start - b.start); r.sorted = true; }
      const cap = tid === 'T0' ? MAIN_ROWS : 3, rows = [], ends = [];
      for (const s of r.items) {
        let i = 0; for (; i < ends.length; i++) if (ends[i] <= s.start) break;
        if (i === ends.length) { if (i < cap) { rows.push([]); ends.push(0); } else { i = ends.indexOf(Math.min(...ends)); } }
        rows[i].push(s); ends[i] = s.end == null ? Infinity : s.end;
      }
      if (!rows.length) rows.push([]);
      if (rows.length !== r.nrows) this.layoutDirty = true;
      r.rows = rows; r.nrows = rows.length;
    }
  }
  // ---------- layout ----------
  buildTree() {
    const kids = new Map(), th = [...this.d.threads.values()].sort((a, b) => a.start - b.start);
    for (const t of th) if (t.id !== 'T0') { const p = this.d.threads.has(t.parent) ? t.parent : 'T0'; (kids.get(p) || kids.set(p, []).get(p)).push(t); }
    const rows = [], seen = new Set(), f = this.filter.toLowerCase();
    const match = t => !f || (t.id + ' ' + t.label + ' ' + (t.agent_type || '') + ' ' + t.state).toLowerCase().includes(f);
    const walk = (pid, depth) => {
      for (const c of kids.get(pid) || []) {
        const g = !f && c.group && this.d.groups.get(c.group);
        if (g) {
          if (seen.has(g.id)) continue; seen.add(g.id);
          const mem = (kids.get(pid) || []).filter(x => x.group === g.id);
          rows.push({ type: 'group', g, mem, depth });
          if (!this.collapsed.has(g.id)) for (const m of mem) { rows.push({ type: 'thread', t: m, depth: depth + 1 }); walk(m.id, depth + 2); }
        } else { if (match(c)) rows.push({ type: 'thread', t: c, depth }); walk(c.id, depth + 1); }
      }
    };
    walk('T0', 0); this.rows = rows; this.treeDirty = false;
  }
  rowH(n) { return Math.max(22, n * ROW + 2 * PAD); }
  t0Height() { const r = this.rec.get('T0'); return this.rowH(r ? r.nrows : 1); }
  doLayout() {
    if (this.treeDirty) this.buildTree();
    let y = 0;
    for (const r of this.rows) {
      r.y = y; r.h = r.type === 'group' ? 22 : this.rowH((this.rec.get(r.t.id) || { nrows: 1 }).nrows); y += r.h;
    }
    this.treeH = y;
    let cy = 0; this.items = []; this.dock = [];
    for (const l of this.lanes) { const h = l.height(this); if (h > 0 && !l.dock) { this.items.push({ l, y: cy, h }); cy += h; } }
    this.contentH = cy; let dh = 0;
    for (const l of this.lanes) { const h = l.height(this); if (h > 0 && l.dock) { this.dock.push({ l, h }); dh += h; } }
    this.dockH = dh; this.scrollY = Math.max(0, Math.min(this.scrollY, this.contentH - (this.H - AXIS - dh))); if (this.scrollY < 0 || isNaN(this.scrollY)) this.scrollY = 0;
    this.layoutDirty = false;
  }
  threadBox(tid) {
    if (!this.items) return null;
    const lane = this.items.find(i => i.l.id === (tid === 'T0' ? 't0' : 'threads')); if (!lane) return null;
    if (tid === 'T0') return { y: AXIS + lane.y - this.scrollY, h: lane.h };
    for (const r of this.rows) if ((r.type === 'thread' && r.t.id === tid) || (r.type === 'group' && this.collapsed.has(r.g.id) && r.g.members.includes(tid))) return { y: AXIS + lane.y + r.y - this.scrollY, h: r.h };
    return null;
  }
  // ---------- view ----------
  // fit(): show the whole session and keep growing with it while live (autoFit), until the user zooms or pans.
  fit() { this.autoFit = true; this.follow = true; this.applyAutoFit(); this.dirty = true; this.syncBtn(); }
  applyAutoFit() { const s = this.sessionStart || this.now - 10, e = Math.max(this.now, s + 1); this.view.v0 = s - 0.5; this.view.v1 = e + (e - s) * 0.03 + 0.5; }
  followMoved() { if (this.autoFit) { const v1 = this.view.v1; this.applyAutoFit(); const moved = v1 !== this.view.v1; return moved; } const w = this.view.v1 - this.view.v0; return Math.abs(this.view.v1 - (this.now + w * 0.03)) > 1e-9; }
  setFollow(on) { this.autoFit = false; this.follow = on; if (on) { const w = this.view.v1 - this.view.v0; this.view.v1 = this.now + w * 0.03; this.view.v0 = this.view.v1 - w; } this.dirty = true; this.syncBtn(); }
  syncBtn() { const b = document.getElementById('btn-follow'); if (b) b.classList.toggle('on', this.follow); }
  zoom(factor, ax) {
    this.autoFit = false;
    const { v0, v1 } = this.view, t = this.follow ? v1 : this.tOf(ax), span = Math.min(Math.max((v1 - v0) * factor, 0.05), 86400);
    const fr = this.follow ? 1 : (t - v0) / (v1 - v0); this.view.v0 = t - span * fr; this.view.v1 = this.view.v0 + span; this.dirty = true;
  }
  pan(dt) { this.autoFit = false; this.view.v0 += dt; this.view.v1 += dt; this.follow = this.view.v1 >= this.now; this.dirty = true; this.syncBtn(); }
  // ---------- drawing ----------
  resize() {
    const r = this.cv.getBoundingClientRect(); this.dpr = window.devicePixelRatio || 1;
    this.W = Math.max(1, Math.floor(r.width)); this.H = Math.max(1, Math.floor(r.height));
    this.cv.width = Math.floor(this.W * this.dpr); this.cv.height = Math.floor(this.H * this.dpr); this.invalidate();
  }
  draw() {
    const t0 = performance.now(), ctx = this.ctx, W = this.W, H = this.H;
    this.dirty = false;
    if (this.autoFit) this.applyAutoFit();
    else if (this.follow) { const w = this.view.v1 - this.view.v0; this.view.v1 = this.now + w * 0.03; this.view.v0 = this.view.v1 - w; }
    this.X0 = LEFT; this.X1 = W; this.k = (W - LEFT) / (this.view.v1 - this.view.v0);
    this.ensureRecs(); if (this.layoutDirty || this.treeDirty) this.doLayout();
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.fillStyle = C.bg; ctx.fillRect(0, 0, W, H);
    ctx.font = '10px ' + FONT; ctx.textBaseline = 'middle';
    if (!this.charW) this.charW = ctx.measureText('MMMMMMMMMM').width / 10;
    const top = AXIS, bot = H - this.dockH;
    this.drawGrid(ctx, top, H);
    // scrolling lanes
    ctx.save(); ctx.beginPath(); ctx.rect(0, top, W, bot - top); ctx.clip();
    for (const it of this.items) { const y = top + it.y - this.scrollY; if (y + it.h < top || y > bot) continue; this.paintLane(ctx, it.l, y, it.h); }
    ctx.save(); ctx.beginPath(); ctx.rect(LEFT, top, W - LEFT, bot - top); ctx.clip();
    for (const o of this.overlays) o(this, ctx);
    ctx.restore(); ctx.restore();
    let dy = bot; for (const d of this.dock) { this.paintLane(ctx, d.l, dy, d.h); dy += d.h; }
    this.drawAxis(ctx); this.drawNow(ctx, top, H);
    ctx.strokeStyle = C.line; ctx.beginPath(); ctx.moveTo(LEFT + .5, 0); ctx.lineTo(LEFT + .5, H); ctx.stroke();
    this.updateHeader();
    this.stats.frames++; this.stats.ms += performance.now() - t0; this.lastFrameMs = performance.now() - t0;
  }
  paintLane(ctx, l, y, h) {
    ctx.save(); ctx.beginPath(); ctx.rect(LEFT, y, this.W - LEFT, h); ctx.clip(); l.draw(this, ctx, y, h); ctx.restore();
    if (l.drawLabel) { ctx.save(); ctx.fillStyle = C.panel; ctx.fillRect(0, y, LEFT, h); ctx.beginPath(); ctx.rect(0, y, LEFT, h); ctx.clip(); l.drawLabel(this, ctx, y, h); ctx.restore(); }
  }
  ticks() {
    const span = this.view.v1 - this.view.v0, raw = span * 90 / (this.W - LEFT); let st = STEPS.find(s => s >= raw) || STEPS[STEPS.length - 1];
    const out = []; for (let t = Math.ceil((this.view.v0 - this.sessionStart) / st) * st; t + this.sessionStart <= this.view.v1; t += st) out.push(t); return { st, out };
  }
  drawGrid(ctx, top, H) {
    const { out } = this.ticks(); ctx.strokeStyle = C.grid; ctx.beginPath();
    for (const t of out) { const x = Math.round(this.xOf(t + this.sessionStart)) + .5; if (x > LEFT) { ctx.moveTo(x, top); ctx.lineTo(x, H); } }
    ctx.stroke();
  }
  drawAxis(ctx) {
    ctx.fillStyle = C.panel; ctx.fillRect(0, 0, this.W, AXIS); ctx.strokeStyle = C.line; ctx.beginPath(); ctx.moveTo(0, AXIS - .5); ctx.lineTo(this.W, AXIS - .5); ctx.stroke();
    ctx.fillStyle = C.muted; ctx.textAlign = 'left'; ctx.fillText('THREADS', 12, AXIS / 2);
    const { st, out } = this.ticks(); ctx.save(); ctx.beginPath(); ctx.rect(LEFT, 0, this.W - LEFT, AXIS); ctx.clip();
    for (const t of out) { const x = this.xOf(t + this.sessionStart); ctx.fillStyle = C.line; ctx.fillRect(Math.round(x), AXIS - 6, 1, 6); ctx.fillStyle = C.muted; ctx.fillText(fmtT(t, st), x + 4, AXIS / 2 - 1); }
    ctx.restore();
  }
  drawNow(ctx, top, H) {
    const x = Math.round(this.xOf(this.now)) + .5; if (x < LEFT || x > this.W) return;
    ctx.strokeStyle = C.main; ctx.globalAlpha = .8; ctx.beginPath(); ctx.moveTo(x, top); ctx.lineTo(x, H); ctx.stroke(); ctx.globalAlpha = 1;
    ctx.fillStyle = C.main; ctx.fillRect(x - 14, AXIS - 12, 28, 11); ctx.fillStyle = C.ink; ctx.textAlign = 'center'; ctx.fillText('now', x, AXIS - 6); ctx.textAlign = 'left';
  }
  // slices of one record in rows starting at y0
  drawSlices(ctx, rec, y0, alpha) {
    if (!rec) return;
    const { v0, v1 } = this.view, now = this.now, k = this.k, X0 = this.X0, cw = this.charW, sel = this.selected;
    let last = null;
    for (let ri = 0; ri < rec.rows.length; ri++) {
      const row = rec.rows[ri], ry = y0 + PAD + ri * ROW + 1, rh = ROW - 2;
      let lo = 0, hi = row.length;
      while (lo < hi) { const m = (lo + hi) >> 1, e = row[m].end ?? now; if (e < v0) lo = m + 1; else hi = m; }
      let runS = 0, runE = -1, runC = null;
      for (let i = lo; i < row.length; i++) {
        const s = row[i]; if (s.start > v1) break;
        const x0 = X0 + (s.start - v0) * k, x1 = X0 + ((s.end ?? now) - v0) * k, w = x1 - x0;
        if (w < 1) {
          if (runC && x0 <= runE + 1) { runE = Math.max(runE, x0 + 1); } else { if (runC) { ctx.fillStyle = runC; ctx.globalAlpha = .55 * alpha; ctx.fillRect(runS, ry + 2, Math.max(1, runE - runS), rh - 4); } runS = x0; runE = x0 + 1; runC = KIND_COLOR[s.kind] || C.muted; }
          continue;
        }
        const c = KIND_COLOR[s.kind] || C.muted;
        if (c !== last) { ctx.fillStyle = c; last = c; }
        ctx.globalAlpha = alpha * (s.end == null ? 1 : .9);
        const cx = Math.max(x0, X0 - 1), cwid = Math.min(x1, this.W + 1) - cx;
        ctx.fillRect(cx, ry, cwid, rh);
        if (s.ok === false) { ctx.globalAlpha = alpha; ctx.strokeStyle = C.failed; ctx.lineWidth = 1.5; ctx.strokeRect(cx + .75, ry + .75, cwid - 1.5, rh - 1.5); ctx.lineWidth = 1; }
        if (sel && sel.id === s.id) { ctx.globalAlpha = 1; ctx.strokeStyle = '#fff'; ctx.strokeRect(cx + .5, ry + .5, cwid - 1, rh - 1); }
        if (alpha === 1 && w > 24) {
          ctx.globalAlpha = 1; ctx.fillStyle = C.ink; ctx.textAlign = 'left';
          const mark = s.kind === 'test' && s.end != null ? (s.ok === false ? ' ✗' : s.ok ? ' ✓' : '') : '';
          const n = Math.floor((Math.min(x1, this.W) - Math.max(x0, X0) - 6) / cw);
          if (n > 1) { let t = s.label + mark; if (t.length > n) t = t.slice(0, n - 1) + '…'; ctx.fillText(t, Math.max(x0, X0) + 3, ry + rh / 2 + .5); }
          last = null;
        }
      }
      if (runC) { ctx.fillStyle = runC; ctx.globalAlpha = .55 * alpha; ctx.fillRect(runS, ry + 2, Math.max(1, runE - runS), rh - 4); last = null; }
    }
    ctx.globalAlpha = 1;
  }
  drawT0(ctx, y, h) { ctx.fillStyle = 'rgba(242,166,90,.06)'; ctx.fillRect(LEFT, y, this.W - LEFT, h); this.drawSlices(ctx, this.rec.get('T0'), y, 1); ctx.fillStyle = C.line; ctx.fillRect(LEFT, y + h - 1, this.W - LEFT, 1); }
  drawT0Label(ctx, y, h) {
    const t = this.d.threads.get('T0'), sel = this.selected && this.selected.id === 'T0';
    ctx.fillStyle = C.main; ctx.fillRect(0, y, 3, h - 1); ctx.font = 'bold 11px ' + FONT; ctx.fillText('T0', 12, y + h / 2); ctx.font = '10px ' + FONT;
    ctx.fillStyle = sel ? '#fff' : C.text; ctx.fillText('main', 40, y + h / 2); if (t) this.chip(ctx, t.state, LEFT - 8, y + h / 2);
    ctx.fillStyle = C.line; ctx.fillRect(0, y + h - 1, LEFT, 1);
  }
  chip(ctx, st, xr, yc) { const c = STATE_COLOR[st] || C.muted; ctx.textAlign = 'right'; ctx.fillStyle = c; ctx.fillText(st, xr, yc); ctx.beginPath(); ctx.arc(xr - st.length * this.charW - 7, yc, 3, 0, 6.3); ctx.fill(); ctx.textAlign = 'left'; }
  visRows(y, h) { const a = this.scrollY - y + AXIS, b = a + this.H; return this.rows.filter(r => r.y + r.h >= a - h && r.y <= b); }
  drawThreads(ctx, y, h) {
    const sy = y; const a = AXIS + this.scrollY - 0, lo = this.scrollY - 0, hi = this.scrollY + this.H;
    for (let i = 0; i < this.rows.length; i++) {
      const r = this.rows[i], ry = y + r.y; if (ry + r.h < AXIS || ry > this.H) continue;
      if (r.type === 'thread') {
        const t = r.t; if (this.selected && this.selected.id === t.id) { ctx.fillStyle = 'rgba(232,220,200,.07)'; ctx.fillRect(LEFT, ry, this.W - LEFT, r.h); }
        // thread lifetime guide
        const gx0 = Math.max(LEFT, this.xOf(t.start)), gx1 = Math.min(this.W, this.xOf(t.end ?? this.now));
        if (gx1 > gx0) { ctx.fillStyle = C.grid; ctx.fillRect(gx0, ry + r.h / 2, gx1 - gx0, 1); }
        this.drawSlices(ctx, this.rec.get(t.id), ry, 1);
      } else {
        ctx.fillStyle = 'rgba(242,166,90,.05)'; ctx.fillRect(LEFT, ry, this.W - LEFT, r.h);
        if (this.collapsed.has(r.g.id)) for (const m of r.mem) this.drawSlices(ctx, this.rec.get(m.id), ry - 2, .22);
      }
      ctx.fillStyle = C.grid; ctx.fillRect(LEFT, ry + r.h - 1, this.W - LEFT, 1);
    }
  }
  drawThreadLabels(ctx, y, h) {
    for (const r of this.rows) {
      const ry = y + r.y; if (ry + r.h < AXIS || ry > this.H) continue; const yc = ry + r.h / 2, ind = 10 + r.depth * 14;
      ctx.fillStyle = C.line; ctx.fillRect(0, ry + r.h - 1, LEFT, 1);
      if (r.type === 'group') {
        const col = this.collapsed.has(r.g.id);
        ctx.fillStyle = C.main; ctx.fillText(col ? '▸' : '▾', ind, yc); ctx.fillStyle = C.muted; ctx.fillText(r.g.label, ind + 14, yc);
      } else {
        const t = r.t, sel = this.selected && this.selected.id === t.id;
        ctx.fillStyle = C.muted; ctx.fillText(t.id, ind, yc); ctx.fillStyle = sel ? '#fff' : C.text;
        const wid = LEFT - ind - 36 - 74, n = Math.max(3, Math.floor(wid / this.charW)); let lab = t.label; if (lab.length > n) lab = lab.slice(0, n - 1) + '…';
        ctx.fillText(lab, ind + 36, yc); this.chip(ctx, t.state, LEFT - 8, yc);
      }
    }
  }
  updateHeader() {
    if (this._hdrAt && performance.now() - this._hdrAt < 200) return; this._hdrAt = performance.now();
    let run = 0; for (const t of this.d.threads.values()) if (t.state === 'running') run++;
    const s = this.session, q = id => document.getElementById(id);
    q('counts').textContent = `${this.d.threads.size} threads · ${this.d.slices.size} slices · ${run} running`;
    const ti = q('sess-title'), tx = s && s.title || ''; if (ti.textContent !== tx) { ti.textContent = tx; ti.title = tx; }
    const lv = q('live'), on = !!(this.connected && s && s.live); lv.classList.toggle('on', on); lv.lastChild.textContent = on ? 'live' : this.connected ? 'idle' : 'offline';
  }
  // ---------- interaction ----------
  hitTest(x, y) {
    if (y < AXIS) return null; let cy = AXIS;
    const bot = this.H - this.dockH;
    if (y >= bot) { let dy = bot; for (const d of this.dock) { if (y < dy + d.h) return d.l.hit && d.l.hit(this, x, y, y - dy); dy += d.h; } return null; }
    for (const it of this.items) { const ly = AXIS + it.y - this.scrollY; if (y >= ly && y < ly + it.h) return it.l.hit ? it.l.hit(this, x, y, y - ly) : null; }
    return null;
  }
  findSlice(rec, ri, x) {
    if (!rec) return null; const row = rec.rows[ri]; if (!row) return null; const t = this.tOf(x), tol = 3 / this.k; let best = null;
    let lo = 0, hi = row.length; while (lo < hi) { const m = (lo + hi) >> 1; if ((row[m].end ?? this.now) < t - tol) lo = m + 1; else hi = m; }
    for (let i = lo; i < row.length && row[i].start <= t + tol; i++) best = row[i]; return best;
  }
  hitT0(x, rel) {
    const t = this.d.threads.get('T0'); if (x < LEFT) return t && { type: 'thread', id: 'T0', item: t };
    const s = this.findSlice(this.rec.get('T0'), Math.floor((rel - PAD) / ROW), x); return s ? { type: 'slice', id: s.id, item: s } : t && { type: 'thread', id: 'T0', item: t };
  }
  hitThreads(x, rel) {
    let r = null; for (const q of this.rows) if (rel >= q.y && rel < q.y + q.h) { r = q; break; } if (!r) return null;
    if (r.type === 'group') return { type: 'group', id: r.g.id, item: r.g };
    if (x < LEFT) return { type: 'thread', id: r.t.id, item: r.t };
    const s = this.findSlice(this.rec.get(r.t.id), Math.floor((rel - r.y - PAD) / ROW), x); return s ? { type: 'slice', id: s.id, item: s } : { type: 'thread', id: r.t.id, item: r.t };
  }
  select(p) { this.selected = p; this.dirty = true; this.emit('select', p); this.cv.dispatchEvent(new CustomEvent('select', { detail: p })); }
  click(p) {
    if (p && p.type === 'group') { const id = p.id; this.collapsed.has(id) ? this.collapsed.delete(id) : this.collapsed.add(id); this.treeDirty = true; this.invalidate(); this.select({ type: 'group', id, item: p.item }); return; }
    this.select(p);
  }
  showTip(p, mx, my) {
    const tip = this.tip; if (!p) { tip.hidden = true; return; }
    let t = '';
    if (p.tip) t = p.tip;
    else if (p.type === 'slice') { const s = p.item, d = (s.end ?? this.now) - s.start; t = `${s.label}\n${s.tool} · ${s.kind} · ${s.thread}\n${fmtD(d)}${s.end == null ? ' (running)' : ''}${s.ok === false ? ' · FAILED' : s.ok ? ' · ok' : ''}\nat ${fmtT(s.start - this.sessionStart, 0.1)}`; }
    else if (p.type === 'thread') { const s = p.item; t = `${s.id} ${s.label}\n${s.state}${s.branch ? ' · ' + s.branch : ''}\n${fmtD((s.end ?? this.now) - s.start)}`; }
    else if (p.type === 'group') t = p.item.label + '\nclick to ' + (this.collapsed.has(p.id) ? 'expand' : 'collapse'); else return void (tip.hidden = true);
    tip.textContent = t; tip.hidden = false; const w = tip.offsetWidth, h = tip.offsetHeight;
    tip.style.left = Math.min(mx + 14, this.W - w - 4) + 'px'; tip.style.top = Math.min(my + 14, this.H - h - 4) + 'px';
  }
  bind() {
    const cv = this.cv; let drag = null;
    const pos = e => { const r = cv.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    new ResizeObserver(() => this.resize()).observe(cv);
    cv.addEventListener('wheel', e => {
      e.preventDefault(); const [x] = pos(e);
      if (e.ctrlKey || e.metaKey) this.zoom(Math.exp(e.deltaY * 0.0025), x);
      else if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) this.pan(((e.deltaX || e.deltaY)) / this.k);
      else { this.scrollY = Math.max(0, Math.min(this.scrollY + e.deltaY, this.contentH - (this.H - AXIS - this.dockH))); this.dirty = true; }
    }, { passive: false });
    cv.addEventListener('pointerdown', e => { cv.setPointerCapture(e.pointerId); const [x, y] = pos(e); drag = { x, y, v0: this.view.v0, moved: false }; cv.focus(); });
    cv.addEventListener('pointermove', e => {
      const [x, y] = pos(e);
      if (drag) { if (Math.abs(x - drag.x) > 4) drag.moved = true; if (drag.moved && drag.x > LEFT) { this.autoFit = false; const dv = (drag.x - x) / this.k; const w = this.view.v1 - this.view.v0; this.view.v0 = drag.v0 + dv; this.view.v1 = this.view.v0 + w; this.follow = this.view.v1 >= this.now; this.dirty = true; this.syncBtn(); } this.showTip(null); return; }
      const p = this.hitTest(x, y); const k = p && p.type + p.id; if (k !== this._hk) { this._hk = k; this.emit('hover', p); }
      cv.style.cursor = p ? 'pointer' : 'default'; this.showTip(p, x, y);
    });
    cv.addEventListener('pointerup', e => { const [x, y] = pos(e); if (drag && !drag.moved) this.click(this.hitTest(x, y)); drag = null; });
    cv.addEventListener('pointerleave', () => { this.showTip(null); this._hk = null; });
    window.addEventListener('keydown', e => {
      const f = document.getElementById('filter'); if (e.target === f) { if (e.key === 'Escape') { f.value = ''; f.blur(); this.setFilter(''); } return; }
      if (e.target.tagName === 'SELECT' || e.metaKey || e.ctrlKey) return;
      if (e.key === 'f') this.setFollow(!this.follow); else if (e.key === '0') this.fit(); else if (e.key === '/') { e.preventDefault(); f.focus(); }
      else if (e.key === 'Escape') this.select(null);
    });
    document.getElementById('filter').addEventListener('input', e => this.setFilter(e.target.value));
    document.getElementById('btn-follow').onclick = () => this.setFollow(!this.follow);
    document.getElementById('btn-fit').onclick = () => this.fit();
  }
  setFilter(v) { this.filter = v.trim(); this.treeDirty = true; this.invalidate(); }
}

export function fmtT(t, st) { const s = Math.abs(t); if (st < 1) return (t < 0 ? '-' : '+') + s.toFixed(st < 0.1 ? 2 : 1) + 's'; const m = Math.floor(s / 60), r = Math.round(s % 60); return (t < 0 ? '-' : '') + (m ? m + ':' + String(r).padStart(2, '0') : '0:' + String(r).padStart(2, '0')); }
export function fmtD(d) { return d < 1 ? Math.round(d * 1000) + ' ms' : d < 60 ? d.toFixed(1) + ' s' : Math.floor(d / 60) + 'm ' + Math.round(d % 60) + 's'; }

// ---------- data source (snapshot + SSE with reconnect, or ?fake=1) ----------
export async function boot() {
  const q = new URLSearchParams(location.search), app = new App(document.getElementById('cv'));
  installPanels(app); window.app = app; const pick = document.getElementById('picker');
  if (q.get('fake')) {
    const { createFake } = await import('./dev/fake.js'); const f = createFake({ speed: +q.get('speed') || 2 });
    pick.innerHTML = '<option>fake-session</option>'; app.connected = true; app.setSnapshot(f.snapshot()); f.deltas(d => app.applyDelta(d)); return app;
  }
  let es = null, retry = 1000, cur = null, timer = null;
  const open = id => {
    cur = id; if (es) es.close(); clearTimeout(timer);
    es = new EventSource(`/api/sessions/${encodeURIComponent(id)}/stream`);
    es.addEventListener('snapshot', e => { retry = 1000; app.connected = true; app.setSnapshot(JSON.parse(e.data)); });
    es.addEventListener('delta', e => app.applyDelta(JSON.parse(e.data)));
    es.onerror = () => { app.connected = false; app.dirty = true; es.close(); timer = setTimeout(() => open(cur), retry); retry = Math.min(retry * 2, 10000); };
  };
  const list = async () => {
    try {
      const ss = await (await fetch('/api/sessions')).json();
      pick.innerHTML = ''; for (const s of ss) { const o = document.createElement('option'); o.value = s.id; o.textContent = `${s.live ? '● ' : ''}${(s.title || s.id).slice(0, 60)} · ${s.id.slice(0, 8)}`; pick.appendChild(o); }
      const want = location.hash.slice(1), s = ss.find(x => x.id === want) || ss.find(x => x.live) || ss[0];
      if (s && !cur) { pick.value = s.id; open(s.id); } else if (cur) pick.value = cur;
    } catch (e) { app.connected = false; app.dirty = true; }
  };
  pick.onchange = () => { location.hash = pick.value; open(pick.value); };
  window.addEventListener('hashchange', () => { const h = location.hash.slice(1); if (h && h !== cur) { pick.value = h; open(h); } });
  await list(); setInterval(list, 5000); return app;
}
if (!window.__AT_NOBOOT) boot();
