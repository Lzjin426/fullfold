#!/usr/bin/env node
/**
 * 矩阵 4：headless Chromium 同视口布局对照（原网页 vs 网页快照）。
 *
 * 无第三方依赖：本地 HTTP 服务提供夹具 → Chrome/Edge headless + CDP（Node 内置 WebSocket）
 * 在相同视口分别读取 body 宽度、主容器宽度与居中偏移，并切换 print 媒体确认打印规则
 * 只在打印态生效、屏幕态不泄漏。输出 JSON 供 tools/harness/matrix.py 断言。
 *
 * 用法：
 *   node tools/harness/layout_compare.mjs <fixtures-manifest.json> <out.json> [chrome-path]
 */
import { spawn } from 'node:child_process';
import { createReadStream, existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

const [, , manifestPath, outPath, chromeArg] = process.argv;
if (!manifestPath || !outPath) {
  console.error('usage: node layout_compare.mjs <manifest.json> <out.json> [chrome-path]');
  process.exit(2);
}

function findChrome(explicit) {
  const candidates = [];
  if (explicit) candidates.push(explicit);
  if (process.env.FULLFOLD_CHROME) candidates.push(process.env.FULLFOLD_CHROME);
  if (process.platform === 'win32') {
    for (const base of [process.env.PROGRAMFILES, process.env['PROGRAMFILES(X86)'], process.env.LOCALAPPDATA]) {
      if (!base) continue;
      candidates.push(path.join(base, 'Google/Chrome/Application/chrome.exe'));
      candidates.push(path.join(base, 'Microsoft/Edge/Application/msedge.exe'));
    }
  } else if (process.platform === 'darwin') {
    candidates.push('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome');
    candidates.push('/Applications/Chromium.app/Contents/MacOS/Chromium');
    candidates.push('/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge');
  } else {
    candidates.push('/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser');
  }
  return candidates.find((candidate) => candidate && existsSync(candidate)) || null;
}

const chrome = findChrome(chromeArg);
if (!chrome) {
  writeFileSync(outPath, JSON.stringify({ ok: false, error: '未找到 Chrome/Edge/Chromium 可执行文件' }, null, 2));
  process.exit(3);
}

const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
const fileMap = new Map();
const contentType = (file) => (file.endsWith('.html') ? 'text/html; charset=utf-8' : 'application/octet-stream');
for (const pair of manifest) {
  for (const key of ['original', 'snapshot']) {
    const file = path.resolve(pair[key]);
    const route = `/${pair.id}/${key}.html`;
    fileMap.set(route, file);
  }
}

const server = http.createServer((req, res) => {
  const route = (req.url || '/').split('?')[0];
  const file = fileMap.get(route);
  if (!file || !existsSync(file)) {
    res.writeHead(404, { 'content-type': 'text/plain' });
    res.end('not found');
    return;
  }
  res.writeHead(200, {
    'content-type': contentType(file),
    'content-length': statSync(file).size,
    'cache-control': 'no-store',
  });
  createReadStream(file).pipe(res);
});

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const port = server.address().port;
const profileDir = mkdtempSync(path.join(os.tmpdir(), 'fullfold-layout-chrome-'));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const chromeArgs = [
  '--headless=new',
  '--remote-debugging-port=0',
  `--user-data-dir=${profileDir}`,
  '--no-first-run',
  '--no-default-browser-check',
  '--disable-gpu',
  '--hide-scrollbars',
  '--disable-extensions',
  '--disable-background-networking',
  '--disable-component-update',
  '--disable-sync',
  '--disable-features=Translate,MediaRouter',
  '--disable-breakpad',
  '--disable-crash-reporter',
  '--noerrdialogs',
  '--mute-audio',
  '--window-size=1280,900',
  'about:blank',
];
// Chrome on Windows 拒绝在 USERPROFILE/HOME 被改写时启用 DevTools；显式
// --user-data-dir 已把全部配置写到临时目录，这里只为浏览器子进程还原宿主
// 用户目录变量（不读写真实配置），其余隔离环境（TEMP/APPDATA/LOCALAPPDATA）保持不变。
const chromeEnv = { ...process.env };
if (process.env.FULLFOLD_HOST_HOME) {
  chromeEnv.HOME = process.env.FULLFOLD_HOST_HOME;
  chromeEnv.USERPROFILE = process.env.FULLFOLD_HOST_HOME;
}

let chromeProc = null;
let ws = null;
let nextId = 1;
const pending = new Map();

function send(method, params = {}, sessionId) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`CDP timeout: ${method}`));
    }, 15000);
    pending.set(id, { resolve, reject, timer, method });
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    try {
      ws.send(JSON.stringify(payload));
    } catch (err) {
      clearTimeout(timer);
      pending.delete(id);
      reject(err);
    }
  });
}

async function launch() {
  let stderr = '';
  chromeProc = spawn(chrome, chromeArgs, { stdio: ['ignore', 'ignore', 'pipe'], env: chromeEnv });
  chromeProc.stderr.on('data', (chunk) => {
    stderr += chunk.toString('utf8');
    if (stderr.length > 20000) stderr = stderr.slice(-20000);
  });
  const deadline = Date.now() + 20000;
  let wsUrl = null;
  while (Date.now() < deadline) {
    const match = /DevTools listening on (ws:\/\/\S+)/.exec(stderr);
    if (match) {
      wsUrl = match[1];
      break;
    }
    if (chromeProc.exitCode !== null) {
      throw new Error(`Chrome exited early code=${chromeProc.exitCode}: ${stderr.slice(-600)}`);
    }
    await sleep(100);
  }
  if (!wsUrl) throw new Error(`Chrome DevTools endpoint timeout: ${stderr.slice(-600)}`);
  ws = new WebSocket(wsUrl);
  ws.addEventListener('message', (event) => {
    let msg;
    try {
      msg = JSON.parse(String(event.data));
    } catch {
      return;
    }
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject, timer, method } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      if (msg.error) reject(new Error(`${method}: ${JSON.stringify(msg.error)}`));
      else resolve(msg.result);
    }
  });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('WebSocket open timeout')), 10000);
    ws.addEventListener('open', () => {
      clearTimeout(timer);
      resolve();
    });
    ws.addEventListener('error', (err) => {
      clearTimeout(timer);
      reject(new Error(`WebSocket error: ${err?.message || 'unknown'}`));
    });
  });
}

async function evaluate(sessionId, expression) {
  const result = await send(
    'Runtime.evaluate',
    { expression, returnByValue: true, awaitPromise: true },
    sessionId,
  );
  if (result.exceptionDetails) {
    throw new Error(`evaluate failed: ${JSON.stringify(result.exceptionDetails)}`);
  }
  return result.result?.value;
}

const METRICS_JS = `(() => {
  const vw = window.innerWidth;
  const bodyRect = document.body.getBoundingClientRect();
  const main = document.querySelector('main.article') || document.querySelector('main') || document.body.firstElementChild || document.body;
  const mr = main.getBoundingClientRect();
  const round = (v) => Math.round(v * 100) / 100;
  return {
    viewportWidth: vw,
    bodyWidth: round(bodyRect.width),
    bodyCenterOffset: round(Math.abs((bodyRect.left + bodyRect.right) / 2 - vw / 2)),
    mainWidth: round(mr.width),
    mainCenterOffset: round(Math.abs((mr.left + mr.right) / 2 - vw / 2)),
    mainLeft: round(mr.left),
    mainRight: round(mr.right),
    printMedia: window.matchMedia('print').matches,
    bodyComputedWidth: getComputedStyle(document.body).width,
  };
})()`;

async function measurePage(sessionId, url, viewport) {
  await send('Emulation.setDeviceMetricsOverride', {
    width: viewport.width,
    height: viewport.height,
    deviceScaleFactor: 1,
    mobile: false,
  }, sessionId);
  await send('Emulation.setEmulatedMedia', { media: '' }, sessionId);
  await send('Page.navigate', { url }, sessionId);
  const deadline = Date.now() + 12000;
  let ready = false;
  while (Date.now() < deadline) {
    try {
      const state = await evaluate(sessionId, 'document.readyState');
      if (state === 'complete') {
        ready = true;
        break;
      }
    } catch {
      // 页面仍在导航中。
    }
    await sleep(100);
  }
  if (!ready) throw new Error(`page load timeout: ${url}`);
  await sleep(80);
  const screen = await evaluate(sessionId, METRICS_JS);
  await send('Emulation.setEmulatedMedia', { media: 'print' }, sessionId);
  await sleep(80);
  const print = await evaluate(sessionId, METRICS_JS);
  await send('Emulation.setEmulatedMedia', { media: '' }, sessionId);
  return { screen, print };
}

let report = { ok: false, browser: chrome, viewport: manifest[0]?.viewport || { width: 1280, height: 900 }, pairs: [] };
try {
  await launch();
  const created = await send('Target.createTarget', { url: 'about:blank' });
  const attached = await send('Target.attachToTarget', { targetId: created.targetId, flatten: true });
  const sessionId = attached.sessionId;
  await send('Page.enable', {}, sessionId);
  await send('Runtime.enable', {}, sessionId);
  // 同视口对照不把「页面是否够长触发滚动条」算进 body/主容器宽度：隐藏滚动条占位。
  await send('Emulation.setScrollbarsHidden', { hidden: true }, sessionId);
  const viewport = manifest[0]?.viewport || { width: 1280, height: 900 };
  for (const pair of manifest) {
    const originalUrl = `http://127.0.0.1:${port}/${pair.id}/original.html`;
    const snapshotUrl = `http://127.0.0.1:${port}/${pair.id}/snapshot.html`;
    const original = await measurePage(sessionId, originalUrl, viewport);
    const snapshot = await measurePage(sessionId, snapshotUrl, viewport);
    report.pairs.push({ id: pair.id, url: pair.description || '', original, snapshot });
  }
  report.ok = true;
  try {
    await send('Browser.close');
  } catch {
    // 浏览器可能已关闭连接。
  }
} catch (err) {
  report = { ...report, ok: false, error: String(err?.message || err) };
} finally {
  try {
    ws?.close();
  } catch {
    // ignore
  }
  try {
    chromeProc?.kill();
  } catch {
    // ignore
  }
  await sleep(150);
  try {
    if (chromeProc && chromeProc.exitCode === null) chromeProc.kill('SIGKILL');
  } catch {
    // ignore
  }
  try {
    server.close();
  } catch {
    // ignore
  }
  try {
    rmSync(profileDir, { recursive: true, force: true });
  } catch {
    // ignore
  }
  writeFileSync(outPath, JSON.stringify(report, null, 2));
}
process.exit(report.ok ? 0 : 1);
