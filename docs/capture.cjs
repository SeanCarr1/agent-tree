// Regenerates the README images from the built-in demo.
//   cargo build --release && node docs/capture.cjs
// Needs Node, Playwright with Chromium, and ffmpeg (for the GIF).
const { chromium } = require('playwright');
const { spawn, execFileSync } = require('child_process');
const fs = require('fs'), path = require('path'), os = require('os');

const BIN = process.env.BIN || path.join(__dirname, '..', 'target', 'release', 'agent-tree');
const OUT = path.join(__dirname, 'images');
const sleep = ms => new Promise(r => setTimeout(r, ms));

async function demo(port, implementers, speed) {
  const p = spawn(BIN, ['demo', '--port', String(port), '--implementers', String(implementers), '--speed', String(speed)], { stdio: 'ignore' });
  for (let i = 0; i < 50; i++) { try { if ((await fetch(`http://127.0.0.1:${port}/api/health`)).ok) return p; } catch {} await sleep(100); }
  p.kill(); throw new Error('demo did not start');
}

async function page(browser, port, w, h, dpr) {
  const pg = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: dpr });
  pg.on('pageerror', e => console.error('pageerror', e.message));
  await pg.goto(`http://127.0.0.1:${port}/`);
  return pg;
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch();

  // 1. Animated GIF of a live session.
  {
    const d = await demo(7801, 9, 50);
    const pg = await page(browser, 7801, 1280, 760, 1);
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-tree-gif-'));
    await sleep(600);
    for (let i = 0; i < 90; i++) { await pg.screenshot({ path: path.join(dir, `f${String(i).padStart(3, '0')}.png`) }); await sleep(200); }
    await pg.close(); d.kill();
    const pal = path.join(dir, 'pal.png');
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-framerate', '6', '-i', path.join(dir, 'f%03d.png'), '-vf', 'scale=960:-1:flags=lanczos,palettegen=max_colors=96', pal]);
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-framerate', '6', '-i', path.join(dir, 'f%03d.png'), '-i', pal, '-lavfi', 'scale=960:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=none', path.join(OUT, 'live.gif')]);
    fs.rmSync(dir, { recursive: true, force: true });
  }

  // 2. Whole finished session, then a close-up of the merge conflict.
  {
    const d = await demo(7802, 9, 80);
    const pg = await page(browser, 7802, 1600, 960, 2);
    await sleep(15000);
    await pg.keyboard.press('0'); await sleep(500);
    await pg.screenshot({ path: path.join(OUT, 'overview.png') });

    await pg.evaluate(() => {
      const app = window.app;
      const m = [...app.d.merges.values()].find(x => x.conflict) || [...app.d.merges.values()][0];
      const a = (m.queued_t || m.merged_t) - 150, b = (m.merged_t || app.now) + 60;
      app.autoFit = false; app.follow = false; app.view.v0 = a; app.view.v1 = b;
      const t = app.d.threads.get(m.thread) || app.d.threads.get('T0');
      const sl = [...app.d.slices.values()].filter(s => s.thread === t.id && s.kind === 'edit').pop();
      app.select(sl ? { type: 'slice', id: sl.id, item: sl } : { type: 'thread', id: t.id, item: t });
      app.syncBtn(); app.dirty = true;
    });
    await sleep(500);
    await pg.screenshot({ path: path.join(OUT, 'conflict.png') });
    await pg.close(); d.kill();
  }

  // 3. Scale: 40 implementers.
  {
    const d = await demo(7803, 40, 120);
    const pg = await page(browser, 7803, 1600, 1100, 2);
    await sleep(14000);
    await pg.keyboard.press('0'); await sleep(500);
    await pg.screenshot({ path: path.join(OUT, 'swarm-40.png') });
    await pg.close(); d.kill();
  }

  await browser.close();
  for (const f of fs.readdirSync(OUT)) console.log(f, Math.round(fs.statSync(path.join(OUT, f)).size / 1024) + ' KB');
})().catch(e => { console.error(e); process.exit(1); });
