// MingDesk promo video: the real board from the built frontend (dist/), run in a plain browser on the made-up
// sample desk in src/desk/mock.ts (never a real desk), captioned in the Four Ounces style, assembled with ffmpeg
// into a silent 1920x1080 H.264 MP4. Loops on a wall in the Bright Hall and doubles as a marketing clip.
//
//   npm run promo                                  (builds first, writes release/mingdesk-promo.mp4)
//   npm run build && node scripts/promo-video.mjs [out.mp4]
//
// Needs ffmpeg with libx264 on PATH. Playwright comes from MingTab's install
// (PLAYWRIGHT=path/to/playwright/index.mjs to use another), as in MingShot's editor-ui-test.mjs.
// Frames are full-resolution screenshots (1280x720 at 1.5x = 1920x1080), held for set times and cross-faded
// between beats, so the UI stays sharp (Playwright's own screen recording is soft). Modelled on MingTab's
// scripts/promo-video.mjs.
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const out = path.resolve(process.argv[2] ?? path.join(root, 'release', 'mingdesk-promo.mp4'));
const work = path.join(os.tmpdir(), `mingdesk-promo-${process.pid}`);
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
mkdirSync(path.dirname(out), { recursive: true });

const pw = process.env.PLAYWRIGHT ?? path.join(os.homedir(), 'Projects/mingtab/node_modules/playwright/index.mjs');
const { chromium } = await import(pw);

const FPS = 30;
const FADE = 0.5;

// Brand art from this repo: the MingDesk icon and the Four Ounces mark (its geometry lives in
// src/FourOuncesMark.tsx; drawn here at the kit's large-size stroke of 6).
const icon = readFileSync(path.join(root, 'public', 'mingdesk.svg'), 'utf8').replace(/<title>.*?<\/title>/, '');
const sized = (px) => icon.replace('<svg ', `<svg width="${px}" height="${px}" `);
const enso = readFileSync(path.join(root, 'src', 'FourOuncesMark.tsx'), 'utf8').match(/const ENSO = '([^']+)'/)[1];
const mark = `<svg viewBox="0 0 104 72" width="208" height="144"><g fill="none" stroke="#EDE8DE" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"><path d="M16 12 L4 44 H32 M26 26 V62"/><path d="M76 32 H98 L76 62 H98"/></g><g transform="translate(52 47) scale(0.43) translate(-50 -50)" fill="#C9A24A"><path d="${enso}"/></g></svg>`;

// Serve the built frontend. Outside Tauri the board shows the sample desk from src/desk/mock.ts.
const port = 4179;
// Vite itself, not through npx: killing npx would leave vite holding the port.
const server = spawn(path.join(root, 'node_modules', '.bin', 'vite'), ['preview', '--port', String(port), '--strictPort'], { cwd: root, stdio: 'ignore' });
process.on('exit', () => server.kill());
const base = `http://localhost:${port}/`;
for (let i = 0; ; i++) {
  try {
    if ((await fetch(base)).ok) break;
  } catch {
    /* not up yet */
  }
  if (i > 50) throw new Error('vite preview did not start (run npm run build first).');
  await new Promise((r) => setTimeout(r, 200));
}

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, deviceScaleFactor: 1.5, colorScheme: 'dark' });
const errors = [];
page.on('pageerror', (e) => errors.push(String(e)));

const open = async (query) => {
  await page.goto(`${base}?${query}`);
  await page.locator('.deskboard').waitFor();
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(500);
};

// --- overlays -------------------------------------------------------------
const OVERLAY_CSS = `
#promo-cap{position:fixed;left:0;right:0;bottom:0;z-index:2147483646;display:flex;align-items:center;gap:18px;
  padding:16px 32px;background:#0E0D0B;border-top:1px solid #2C2A26;pointer-events:none}
#promo-cap .k{font:400 12px 'Archivo Black',sans-serif;letter-spacing:.18em;color:#C9A24A;white-space:nowrap}
#promo-cap .l{font:600 24px/1.2 Inter,sans-serif;color:#EDE8DE;letter-spacing:-.01em}
#promo-card{position:fixed;inset:0;z-index:2147483647;background:#0E0D0B;color:#EDE8DE;display:flex;flex-direction:column;
  align-items:center;justify-content:center;gap:22px;text-align:center}
#promo-card .row{display:flex;align-items:center;gap:26px}
#promo-card .n{font:400 64px 'Archivo Black',sans-serif;letter-spacing:.04em}
#promo-card .t{font:600 34px Inter,sans-serif;color:#EDE8DE}
#promo-card .s{font:400 22px Inter,sans-serif;color:#9A948A}
#promo-card .g{font:400 22px Inter,sans-serif;color:#C9A24A}
#promo-card .h{font:400 30px 'Songti SC','STSong','Noto Serif CJK SC',serif;color:#C9A24A;letter-spacing:.3em}
.promo-hit{outline:3px solid #C9A24A !important;outline-offset:3px !important;border-radius:6px}`;

const ensureCss = () =>
  page.evaluate((css) => {
    if (!document.getElementById('promo-css')) {
      const s = document.createElement('style');
      s.id = 'promo-css';
      s.textContent = css;
      document.head.append(s);
    }
  }, OVERLAY_CSS);

const caption = async (label, line, lift = 0) => {
  await ensureCss();
  await page.evaluate(
    ([label, line, lift]) => {
      document.getElementById('promo-cap')?.remove();
      if (!line) return;
      const d = document.createElement('div');
      d.id = 'promo-cap';
      d.innerHTML = `<span class="k"></span><span class="l"></span>`;
      d.querySelector('.k').textContent = label;
      d.querySelector('.l').textContent = line;
      d.style.bottom = `${lift}px`;
      document.body.append(d);
    },
    [label, line, lift],
  );
};

const card = async (html) => {
  await ensureCss();
  await page.evaluate((html) => {
    document.getElementById('promo-card')?.remove();
    if (!html) return;
    const d = document.createElement('div');
    d.id = 'promo-card';
    d.innerHTML = html;
    document.body.append(d);
  }, html);
  await page.evaluate(() => document.fonts.ready);
};

const highlight = (locator, on) => locator.evaluate((el, on) => el.classList.toggle('promo-hit', on), on);

// --- frames ---------------------------------------------------------------
const beats = [];
let frameNo = 0;
const beat = () => beats.push([]) && beats[beats.length - 1];
const shot = async (seconds) => {
  const file = path.join(work, `f${String(frameNo++).padStart(4, '0')}.png`);
  await page.screenshot({ path: file });
  beats[beats.length - 1].push({ file, seconds });
};

await open('view=desk');

// 1. Title
beat();
await card(
  `<div class="row"><div style="width:120px;height:120px">${sized(120)}</div><div class="n">MINGDESK</div></div>` +
    `<div class="h">明窗淨几</div>` +
    `<div class="t">A bright window and a clean desk.</div>` +
    `<div class="s">Every app window on one board, as a list or a picture of your screens.</div>`,
);
await shot(4);
await card('');

// 2. Desk view first: it's the picture nobody else has (and a tour stop in the Bright Hall is short).
// Then click a spot to list what's stacked there.
beat();
await caption('DESK', 'A picture of your screens: each display to scale, where it really sits.');
await shot(5);

beat();
// Click a spot: every window stacked there.
await caption('STACK', 'Click a spot to list every window stacked there, front to back.');
const middle = page.locator('.screen').nth(1);
const mb = await middle.boundingBox();
const spot = { x: mb.x + mb.width * 0.42, y: mb.y + mb.height * 0.45 };
await page.mouse.move(spot.x, spot.y);
await page.waitForTimeout(250);
await shot(1.6);
await page.mouse.click(spot.x, spot.y);
await page.waitForTimeout(400);
await shot(3.6);
await page.keyboard.press('Escape');


// List view
await open('view=list');

// 3. List view
beat();
await caption('LIST', 'Every window on every display, front to back. Kept up to date live.');
await shot(4.5);
const minimized = page.locator('.sub-label .fold', { hasText: 'Minimized' }).first();
await caption('FOLD', 'Fold away any group: a display, a desktop, minimized windows.');
await highlight(minimized, true);
await shot(1.6);
await highlight(minimized, false);
await minimized.click();
await page.waitForTimeout(250);
await shot(2.6);
await minimized.click();

// 3. Find a window and go to it
beat();
await caption('FIND', 'Type to find a window. Click it to bring it to the front.');
const filterBox = page.getByRole('searchbox', { name: 'Filter windows' });
await filterBox.click();
await shot(0.6);
for (const ch of 'quarterly') {
  await page.keyboard.type(ch);
  await page.waitForTimeout(120);
  await shot(0.13);
}
await page.waitForTimeout(300);
await shot(1.4);
const hit = page.locator('.row-main', { hasText: 'Quarterly plan' }).first();
await highlight(hit, true);
await shot(1.4);
await highlight(hit, false);
await hit.click();
await page.waitForTimeout(300);
await shot(2.4);
await filterBox.fill('');

// 4. By app
beat();
await page.getByRole('button', { name: 'By app' }).click();
await page.waitForTimeout(300);
await caption('BY APP', 'Or group them by app, and bring all of an app’s windows forward.');
await shot(4.5);
await page.getByRole('button', { name: 'By display' }).click();

// 6. Display setups: a missing monitor shows as a ghost
beat();
await open('view=desk&mock=ghost');
await caption('SETUPS', 'Remembers each set of displays. A missing monitor shows as a ghost.');
await shot(4.5);

// 7. End card
beat();
await card(
  `<div class="row"><div style="width:96px;height:96px">${sized(96)}</div><div class="n" style="font-size:52px">MINGDESK</div></div>` +
    `<div class="t">Free for Mac and Windows</div>` +
    `<div style="margin-top:28px">${mark}</div><div class="s">A Four Ounces tool · <span class="g">fourounces.live</span></div>`,
);
await shot(4.5);

await browser.close();
server.kill();
if (errors.length) console.warn('Page errors:\n' + errors.join('\n'));

// --- assemble -------------------------------------------------------------
const ff = (args) => execFileSync('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args], { stdio: 'inherit' });
const clips = beats.map((frames, i) => {
  // Each frame is looped for exactly its hold time, then the frames are joined.
  const inputs = frames.flatMap((f) => ['-loop', '1', '-framerate', String(FPS), '-t', String(f.seconds), '-i', f.file]);
  const join = frames.map((_, k) => `[${k}:v]scale=1920:1080:flags=lanczos,setsar=1,format=yuv420p[f${k}]`).join(';');
  const concat = `${frames.map((_, k) => `[f${k}]`).join('')}concat=n=${frames.length}:v=1:a=0[v]`;
  const clip = path.join(work, `beat${i}.mp4`);
  ff([...inputs, '-filter_complex', `${join};${concat}`, '-map', '[v]', '-c:v', 'libx264', '-crf', '14', '-preset', 'slow', '-r', String(FPS), clip]);
  // Measure the clip: the concat demuxer's timing differs a little from the sum of holds.
  const seconds = Number(
    execFileSync('ffprobe', ['-v', 'error', '-show_entries', 'format=duration', '-of', 'csv=p=0', clip]).toString().trim(),
  );
  return { clip, seconds };
});

// Cross-fade the beats into one clip.
const inputs = clips.flatMap((c) => ['-i', c.clip]);
let filter = '';
let last = '[0:v]';
let offset = 0;
for (let i = 1; i < clips.length; i++) {
  offset += clips[i - 1].seconds - FADE;
  const label = i === clips.length - 1 ? '[v]' : `[x${i}]`;
  filter += `${last}[${i}:v]xfade=transition=fade:duration=${FADE}:offset=${offset.toFixed(3)}${label};`;
  last = label;
}
const total = offset + clips[clips.length - 1].seconds;
filter += `[v]fade=t=in:st=0:d=0.4,fade=t=out:st=${(total - 0.6).toFixed(3)}:d=0.6[out]`;
ff([...inputs, '-filter_complex', filter, '-map', '[out]', '-an', '-c:v', 'libx264', '-crf', '16', '-preset', 'slow', '-pix_fmt', 'yuv420p', '-r', String(FPS), '-movflags', '+faststart', out]);
rmSync(work, { recursive: true, force: true });
console.log(`→ ${out} (${total.toFixed(1)} s)`);
