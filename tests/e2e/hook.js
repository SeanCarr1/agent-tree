// Checks that a session fed through `agent-tree hook` shows up. Usage: node hook.js <url> <session-id> <screenshot.png>
const { chromium } = require('playwright');
(async () => {
  const [url, sid, shot = 'hook.png'] = process.argv.slice(2);
  const sessions = await (await fetch(url + 'api/sessions')).json();
  const s = sessions.find((x) => x.id === sid);
  if (!s) { console.error('session not found', JSON.stringify(sessions)); process.exit(1); }
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1400, height: 800 } });
  const errors = [];
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('pageerror', (e) => errors.push('pageerror: ' + e.message));
  await page.goto(url + '#' + sid);
  await page.waitForFunction(() => window.app && window.app.session, null, { timeout: 15000 });
  await page.waitForTimeout(1500);
  await page.screenshot({ path: shot });
  await browser.close();
  console.log(JSON.stringify({ session: s, console_errors: errors }));
  process.exit(errors.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
