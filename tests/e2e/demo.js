// Drives the viewer against a running `agent-tree demo`. Usage: node demo.js <url> <screenshot.png>
const { chromium } = require('playwright');
(async () => {
  const [url = 'http://127.0.0.1:7878/', shot = 'demo.png'] = process.argv.slice(2);
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  const errors = [];
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('pageerror', (e) => errors.push('pageerror: ' + e.message));
  await page.goto(url);
  await page.waitForFunction(() => window.app && window.app.session, null, { timeout: 15000 });
  await page.waitForTimeout(6000); // let the paced demo run
  await page.screenshot({ path: shot });

  const state = await page.evaluate(() => ({
    live: document.querySelector('#live b').textContent,
    counts: document.querySelector('#counts').textContent,
    title: document.querySelector('#sess-title').textContent,
  }));

  // Frame times (rAF deltas) while zooming and panning with real input events.
  await page.evaluate(() => {
    window.__dt = []; let last = performance.now();
    const f = (t) => { window.__dt.push(t - last); last = t; requestAnimationFrame(f); };
    requestAnimationFrame(f);
  });
  const box = await page.locator('#cv').boundingBox();
  const cx = box.x + box.width / 2, cy = box.y + box.height / 2;
  await page.mouse.move(cx, cy);
  for (let i = 0; i < 120; i++) {
    await page.keyboard.down('Control');
    await page.mouse.wheel(0, i < 60 ? -60 : 60); // zoom in then out
    await page.keyboard.up('Control');
    await page.keyboard.down('Shift');
    await page.mouse.wheel(0, i % 2 ? 80 : -80); // pan
    await page.keyboard.up('Shift');
    await page.mouse.wheel(0, 40); // vertical scroll
    await page.waitForTimeout(16);
  }
  const dt = await page.evaluate(() => window.__dt.slice(2));
  const avg = dt.reduce((a, b) => a + b, 0) / dt.length;
  const sorted = [...dt].sort((a, b) => a - b);
  const p95 = sorted[Math.floor(sorted.length * 0.95)];
  await browser.close();

  console.log(JSON.stringify({ state, frames: dt.length, avg_frame_ms: +avg.toFixed(2), p95_frame_ms: +p95.toFixed(2), console_errors: errors }));
  if (errors.length) process.exit(1);
  if (!state.counts) { console.error('no thread counts shown'); process.exit(1); }
  if (avg > 33) { console.error('average frame time over 33 ms'); process.exit(1); }
})().catch((e) => { console.error(e); process.exit(2); });
