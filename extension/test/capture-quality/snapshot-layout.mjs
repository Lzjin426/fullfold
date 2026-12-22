#!/usr/bin/env node
/**
 * 网页快照真浏览器布局度量对照（硬门禁，离线自包含）：
 *
 * 1. 用当前工作树的 `buildSnapshotDocument` 将 `layout-fixtures.mjs` 的原网页生成本地快照；
 * 2. 在本机已安装的 Chrome / Edge / Chromium（headless）中，以同一视口分别加载
 *    原网页与快照（全部由本地 127.0.0.1 服务器提供，不访问外网）；
 * 3. 对比 `body` 宽度、主容器宽度与居中偏移，容差内才算通过；
 * 4. 对 print 样式夹具额外校验屏幕态标记色与宽度：`media="print"` / `@media print`
 *    绝不能泄漏到屏幕态（例如把主栏压窄成 480px）。
 *
 * 运行：
 *   cd extension && node test/capture-quality/snapshot-layout.mjs
 *   # 指定浏览器：
 *   FULLFOLD_CHROME="/path/to/chrome" node test/capture-quality/snapshot-layout.mjs
 *   # 输出 JSON（建议写到仓库外临时目录）：
 *   node test/capture-quality/snapshot-layout.mjs --json /tmp/fullfold-snapshot-layout.json
 *
 * 环境要求：Node.js ≥ 22（使用内置全局 WebSocket 连接 CDP；缺省会以退出码 2 明确报环境缺失），
 * 以及本机已安装 Chrome / Edge / Chromium。
 * 退出码：0 全部通过；1 布局断言失败；2 环境缺失（找不到浏览器 / Node 版本不足 / 无法加载快照构建器）。
 * 本脚本不属于离线 Vitest 套件，不随 npm test / check.py --dev 默认运行，不访问真实站点。
 */
import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer as createViteServer } from 'vite';
import { JSDOM } from 'jsdom';
import { LAYOUT_CASES } from './layout-fixtures.mjs';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const EXTENSION_DIR = path.resolve(SCRIPT_DIR, '../..');
const VIEWPORT = { width: 1280, height: 900 };
const BROWSER_TIMEOUT_MS = 20_000;
const PIXEL_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function log(...args) {
  console.log(...args);
}

function failEnv(message) {
  console.error(`[snapshot-layout] 环境缺失：${message}`);
  process.exitCode = 2;
}

function parseArgs(argv) {
  const out = { jsonPath: '' };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--json') {
      out.jsonPath = argv[i + 1] ?? '';
      i += 1;
    } else if (arg === '--help' || arg === '-h') {
      console.log('用法：node test/capture-quality/snapshot-layout.mjs [--json <输出路径>]');
      process.exit(0);
    } else {
      console.error(`未知参数：${arg}`);
      console.error('用法：node test/capture-quality/snapshot-layout.mjs [--json <输出路径>]');
      process.exit(2);
    }
  }
  return out;
}

/* ------------------------------------------------------------------ */
/* 浏览器发现                                                          */
/* ------------------------------------------------------------------ */

function candidateBrowsers() {
  const env = process.env;
  const list = [
    env.FULLFOLD_CHROME,
    env.CHROME_PATH,
    env.PUPPETEER_EXECUTABLE_PATH,
    env.EDGE_PATH,
    env.CHROMIUM_PATH,
  ];
  if (process.platform === 'win32') {
    const programFiles = [env.PROGRAMFILES, env['PROGRAMFILES(X86)'], env.ProgramW6432].filter(Boolean);
    const locals = [env.LOCALAPPDATA, env.APPDATA].filter(Boolean);
    for (const base of programFiles) {
      list.push(path.join(base, 'Google/Chrome/Application/chrome.exe'));
      list.push(path.join(base, 'Microsoft/Edge/Application/msedge.exe'));
      list.push(path.join(base, 'Chromium/Application/chrome.exe'));
    }
    for (const base of locals) {
      list.push(path.join(base, 'Google/Chrome/Application/chrome.exe'));
      list.push(path.join(base, 'Microsoft/Edge/Application/msedge.exe'));
      list.push(path.join(base, 'Chromium/Application/chrome.exe'));
    }
    const names = ['chrome.exe', 'msedge.exe', 'chromium.exe'];
    for (const dir of (env.PATH ?? '').split(path.delimiter).filter(Boolean)) {
      for (const name of names) list.push(path.join(dir, name));
    }
  } else if (process.platform === 'darwin') {
    list.push(
      '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
      '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
      '/Applications/Chromium.app/Contents/MacOS/Chromium',
      '/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary',
    );
  } else {
    for (const dir of (env.PATH ?? '').split(path.delimiter).filter(Boolean)) {
      for (const name of ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser', 'microsoft-edge']) {
        list.push(path.join(dir, name));
      }
    }
  }
  const seen = new Set();
  return list.filter((item) => {
    if (!item || typeof item !== 'string') return false;
    const key = item.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function discoverBrowser() {
  const found = candidateBrowsers().find((candidate) => {
    try {
      return existsSync(candidate);
    } catch {
      return false;
    }
  });
  if (found) return found;
  return null;
}

/* ------------------------------------------------------------------ */
/* 本地服务器与快照生成                                                */
/* ------------------------------------------------------------------ */

function startServer() {
  const routes = new Map();
  const server = http.createServer((req, res) => {
    try {
      const url = new URL(req.url ?? '/', 'http://127.0.0.1');
      const route = routes.get(url.pathname);
      if (!route) {
        res.writeHead(404, { 'content-type': 'text/plain; charset=utf-8' });
        res.end('not found');
        return;
      }
      res.writeHead(200, {
        'content-type': route.contentType,
        'cache-control': 'no-store',
      });
      res.end(route.body);
    } catch (error) {
      res.writeHead(500, { 'content-type': 'text/plain; charset=utf-8' });
      res.end(String(error));
    }
  });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      const port = typeof address === 'object' && address ? address.port : 0;
      resolve({
        server,
        routes,
        origin: `http://127.0.0.1:${port}`,
        close: () =>
          new Promise((done) => {
            server.closeAllConnections?.();
            server.close(() => done());
          }),
      });
    });
  });
}

function setJsdomGlobals(win) {
  // 只补快照构建中用到的 DOM 类；不要覆盖 Node 全局 Event（undici WebSocket 依赖它）。
  const names = [
    'CSSRule',
    'CSSStyleRule',
    'CSSMediaRule',
    'CSSImportRule',
    'Node',
    'Element',
    'HTMLElement',
    'HTMLImageElement',
    'HTMLVideoElement',
    'DOMParser',
  ];
  for (const name of names) {
    if (win[name] !== undefined) globalThis[name] = win[name];
  }
}

async function prepareCases(routes, origin, snapshotBuilder) {
  routes.set('/assets/layout-pixel.png', { contentType: 'image/png', body: PIXEL_PNG });
  const prepared = [];
  for (const item of LAYOUT_CASES) {
    const originalUrl = `${origin}${item.path}`;
    const snapshotPath = `/layout/${item.id}/snapshot`;
    const snapshotUrl = `${origin}${snapshotPath}`;
    const html = item.buildHtml();
    const dom = new JSDOM(html, { url: originalUrl, pretendToBeVisual: true });
    setJsdomGlobals(dom.window);
    let snapshot;
    try {
      snapshot = snapshotBuilder.buildSnapshotDocument(dom.window.document, originalUrl);
    } finally {
      dom.window.close();
    }
    const external = Array.from(
      new Set(
        (snapshot.html.match(/https?:\/\/[^\s"'<>)]+/g) ?? []).filter(
          (url) => !url.startsWith(origin) && !url.startsWith(`${origin}/`),
        ),
      ),
    );
    if (external.length > 0) {
      throw new Error(
        `布局夹具 ${item.id} 的快照仍引用外部地址（离线布局对照不允许联网）：${external.slice(0, 3).join(', ')}`,
      );
    }
    routes.set(item.path, { contentType: 'text/html; charset=utf-8', body: html });
    routes.set(snapshotPath, {
      contentType: 'text/html; charset=utf-8',
      body: snapshot.html,
    });
    prepared.push({
      ...item,
      snapshotUrl,
      originalUrl,
      snapshotHtmlBytes: Buffer.byteLength(snapshot.html, 'utf8'),
    });
  }
  return prepared;
}

/* ------------------------------------------------------------------ */
/* Headless Chromium + CDP                                             */
/* ------------------------------------------------------------------ */

function terminateProcess(proc) {
  if (!proc || proc.exitCode !== null) return;
  try {
    if (process.platform === 'win32') {
      spawnSync('taskkill', ['/pid', String(proc.pid), '/T', '/F'], {
        stdio: 'ignore',
      });
    } else {
      proc.kill('SIGTERM');
      const timer = setTimeout(() => {
        try {
          if (proc.exitCode === null) proc.kill('SIGKILL');
        } catch {
          // ignore
        }
      }, 2000);
      timer.unref?.();
    }
  } catch {
    // ignore
  }
}

async function launchBrowser(browserPath, tmpRoot) {
  const profileDir = path.join(tmpRoot, 'chrome-profile');
  const args = [
    '--headless=new',
    '--disable-gpu',
    '--no-sandbox',
    '--disable-dev-shm-usage',
    '--remote-debugging-port=0',
    `--user-data-dir=${profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-background-networking',
    '--disable-component-update',
    '--disable-sync',
    '--disable-default-apps',
    '--no-proxy-server',
    '--mute-audio',
    '--hide-scrollbars',
    '--force-device-scale-factor=1',
    `--window-size=${VIEWPORT.width},${VIEWPORT.height}`,
    '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
    'about:blank',
  ];
  const proc = spawn(browserPath, args, { stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  proc.stderr.on('data', (chunk) => {
    stderr += chunk.toString('utf8');
  });
  let wsUrl;
  try {
    wsUrl = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        cleanup();
        // 超时必须杀掉已启动的浏览器子进程（及 Windows 进程树），否则会在 finally 之前泄漏。
        terminateProcess(proc);
        reject(new Error(`等待浏览器 DevTools 超时：${stderr.slice(-1000)}`));
      }, BROWSER_TIMEOUT_MS);
      const onData = () => {
        const match = /DevTools listening on (ws:\/\/\S+)/.exec(stderr);
        if (match) {
          clearTimeout(timer);
          cleanup();
          resolve(match[1]);
        }
      };
      const onExit = (code) => {
        clearTimeout(timer);
        cleanup();
        reject(new Error(`浏览器提前退出（code=${code}）：${stderr.slice(-1000)}`));
      };
      const onError = (error) => {
        clearTimeout(timer);
        cleanup();
        terminateProcess(proc);
        reject(new Error(`无法启动浏览器：${error instanceof Error ? error.message : String(error)}`));
      };
      const cleanup = () => {
        proc.stderr.off('data', onData);
        proc.off('exit', onExit);
        proc.off('error', onError);
      };
      proc.stderr.on('data', onData);
      proc.once('exit', onExit);
      proc.once('error', onError);
      onData();
    });
  } catch (error) {
    terminateProcess(proc);
    throw error;
  }
  return { proc, wsUrl, stderr: () => stderr };
}

function makeCdp(ws) {
  let nextId = 1;
  const pending = new Map();
  ws.addEventListener('message', (event) => {
    let msg;
    try {
      msg = JSON.parse(String(event.data));
    } catch {
      return;
    }
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject, timer } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      if (msg.error) reject(new Error(JSON.stringify(msg.error)));
      else resolve(msg.result);
    }
  });
  const send = (method, params = {}, sessionId) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`CDP 超时：${method}`));
        }
      }, BROWSER_TIMEOUT_MS);
      pending.set(id, { resolve, reject, timer });
      ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    });
  };
  const evaluate = async (sessionId, expression, awaitPromise = true) => {
    const res = await send(
      'Runtime.evaluate',
      { expression, awaitPromise, returnByValue: true },
      sessionId,
    );
    if (res.exceptionDetails) {
      throw new Error(`页面脚本执行失败：${JSON.stringify(res.exceptionDetails).slice(0, 800)}`);
    }
    return res.result?.value;
  };
  return { send, evaluate };
}

async function openTarget(cdp) {
  const { targetId } = await cdp.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  await cdp.send('Runtime.enable', {}, sessionId);
  await cdp.send('Page.enable', {}, sessionId);
  await cdp.send(
    'Emulation.setDeviceMetricsOverride',
    {
      width: VIEWPORT.width,
      height: VIEWPORT.height,
      deviceScaleFactor: 1,
      mobile: false,
    },
    sessionId,
  );
  return { targetId, sessionId };
}

async function navigateAndMeasure(cdp, sessionId, url, mainSelector, markerSelector) {
  await cdp.send('Page.navigate', { url }, sessionId);
  const deadline = Date.now() + BROWSER_TIMEOUT_MS;
  let state = '';
  while (Date.now() < deadline) {
    try {
      const info = await cdp.evaluate(
        sessionId,
        '({ href: location.href.split("#")[0], state: document.readyState })',
        false,
      );
      state = info?.state ?? '';
      if (state === 'complete' && info?.href === url) break;
    } catch {
      // 页面切换中，继续重试。
    }
    await sleep(50);
  }
  if (state !== 'complete') throw new Error(`加载超时：${url}`);
  await cdp.evaluate(
    sessionId,
    'new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))',
  );
  const expression = `(() => {
    const main = document.querySelector(${JSON.stringify(mainSelector)});
    if (!main) return { error: '未找到主容器 ' + ${JSON.stringify(mainSelector)} };
    const bodyRect = document.body.getBoundingClientRect();
    const rect = main.getBoundingClientRect();
    const mainStyle = getComputedStyle(main);
    const bodyStyle = getComputedStyle(document.body);
    const marker = ${markerSelector ? `document.querySelector(${JSON.stringify(markerSelector)})` : 'null'};
    const markerStyle = marker ? getComputedStyle(marker) : null;
    return {
      url: location.href,
      readyState: document.readyState,
      viewportWidth: window.innerWidth,
      viewportHeight: window.innerHeight,
      bodyWidth: bodyRect.width,
      bodyLeft: bodyRect.left,
      bodyComputedWidth: bodyStyle.width,
      bodyBackground: bodyStyle.backgroundColor,
      mainWidth: rect.width,
      mainLeft: rect.left,
      mainRight: rect.right,
      mainMaxWidth: mainStyle.maxWidth,
      mainCenterOffset: (rect.left + rect.right) / 2 - (bodyRect.left + bodyRect.width / 2),
      markerBackground: markerStyle ? markerStyle.backgroundColor : null,
      markerColor: markerStyle ? markerStyle.color : null,
      scrollWidth: document.documentElement.scrollWidth,
      scrollHeight: document.documentElement.scrollHeight,
    };
  })()`;
  const metrics = await cdp.evaluate(sessionId, expression, true);
  if (metrics?.error) throw new Error(metrics.error);
  return metrics;
}

function round(value) {
  return Math.round(Number(value) * 100) / 100;
}

function compareMetrics(item, original, snapshot) {
  const tolerance = Number(item.tolerancePx ?? 2);
  const checks = [];
  const add = (name, ok, detail) => checks.push({ name, ok, detail });
  const delta = (a, b) => round(Math.abs(Number(a) - Number(b)));

  const bodyDelta = delta(original.bodyWidth, snapshot.bodyWidth);
  add(
    'body 宽度',
    bodyDelta <= tolerance,
    `原页 ${round(original.bodyWidth)}px，快照 ${round(snapshot.bodyWidth)}px，Δ=${bodyDelta}px（容差 ±${tolerance}px）`,
  );
  const mainDelta = delta(original.mainWidth, snapshot.mainWidth);
  add(
    '主容器宽度',
    mainDelta <= tolerance,
    `原页 ${round(original.mainWidth)}px，快照 ${round(snapshot.mainWidth)}px，Δ=${mainDelta}px（容差 ±${tolerance}px）`,
  );
  const centerDelta = delta(original.mainCenterOffset, snapshot.mainCenterOffset);
  add(
    '主容器居中偏移',
    centerDelta <= tolerance,
    `原页 ${round(original.mainCenterOffset)}px，快照 ${round(snapshot.mainCenterOffset)}px，Δ=${centerDelta}px（容差 ±${tolerance}px）`,
  );

  if (item.expectedScreenMarkerColor) {
    add(
      '屏幕态标记色（print 不泄漏）',
      original.markerBackground === item.expectedScreenMarkerColor &&
        snapshot.markerBackground === item.expectedScreenMarkerColor &&
        snapshot.markerBackground !== item.printOnlyMarkerColor,
      `期望 ${item.expectedScreenMarkerColor}；原页 ${original.markerBackground}，快照 ${snapshot.markerBackground}`,
    );
  }
  if (item.printWidthSignature) {
    const signature = Number(item.printWidthSignature);
    add(
      'print body 宽度未压窄',
      Math.abs(original.bodyWidth - signature) > tolerance &&
        Math.abs(snapshot.bodyWidth - signature) > tolerance,
      `print 宽度签名 ${signature}px；原页 ${round(original.bodyWidth)}px，快照 ${round(snapshot.bodyWidth)}px`,
    );
  }
  if (item.printMainWidthSignature) {
    const signature = Number(item.printMainWidthSignature);
    add(
      'print 主栏宽度未压窄',
      Math.abs(original.mainWidth - signature) > tolerance &&
        Math.abs(snapshot.mainWidth - signature) > tolerance,
      `print 主栏签名 ${signature}px；原页 ${round(original.mainWidth)}px，快照 ${round(snapshot.mainWidth)}px`,
    );
  }
  return {
    passed: checks.every((check) => check.ok),
    tolerancePx: tolerance,
    deltas: { body: bodyDelta, main: mainDelta, centerOffset: centerDelta },
    checks,
  };
}

/* ------------------------------------------------------------------ */
/* 主流程                                                              */
/* ------------------------------------------------------------------ */

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const explicitChrome = (process.env.FULLFOLD_CHROME ?? '').trim();
  if (explicitChrome && !existsSync(explicitChrome)) {
    failEnv(
      `FULLFOLD_CHROME 指向的浏览器不存在：${explicitChrome}。请修正路径或取消该环境变量后重跑；当前未执行任何布局对照（非通过）。`,
    );
    return;
  }
  const browserPath = discoverBrowser();
  if (!browserPath) {
    failEnv(
      '未找到可用的 Chrome / Edge / Chromium。请安装浏览器，或用 FULLFOLD_CHROME 指定可执行文件路径后重跑；当前未执行任何布局对照（非通过）。',
    );
    return;
  }
  if (!existsSync(path.join(EXTENSION_DIR, 'node_modules'))) {
    failEnv(
      `缺少 ${path.join(EXTENSION_DIR, 'node_modules')}，请先在 extension 目录执行 npm ci 后重跑。`,
    );
    return;
  }
  if (typeof WebSocket !== 'function') {
    failEnv(
      `当前 Node.js ${process.version} 没有内置全局 WebSocket；请升级到 Node.js ≥ 22 后重跑。`,
    );
    return;
  }

  const tmpRoot = await mkdtemp(path.join(os.tmpdir(), 'ff-snapshot-layout-'));
  let vite = null;
  let local = null;
  let browser = null;
  let ws = null;
  const report = {
    kind: 'fullfold-snapshot-layout-report',
    generatedAt: new Date().toISOString(),
    browser: browserPath,
    viewport: VIEWPORT,
    cases: [],
    passed: 0,
    failed: 0,
  };

  try {
    log(`[snapshot-layout] 浏览器：${browserPath}`);
    log(`[snapshot-layout] 视口：${VIEWPORT.width}×${VIEWPORT.height}（headless Chromium，离线本地页面）`);

    vite = await createViteServer({
      root: EXTENSION_DIR,
      configFile: false,
      cacheDir: path.join(tmpRoot, 'vite-cache'),
      appType: 'custom',
      logLevel: 'error',
      server: { middlewareMode: true },
    });
    let snapshotBuilder;
    try {
      snapshotBuilder = await vite.ssrLoadModule('/src/lib/snapshot.ts');
    } catch (error) {
      failEnv(
        `无法加载当前工作树的快照构建器 src/lib/snapshot.ts：${error instanceof Error ? error.message : String(error)}`,
      );
      return;
    }

    local = await startServer();
    const cases = await prepareCases(local.routes, local.origin, snapshotBuilder);

    browser = await launchBrowser(browserPath, tmpRoot);
    ws = new WebSocket(browser.wsUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener('open', resolve, { once: true });
      ws.addEventListener('error', () => reject(new Error('无法连接浏览器 DevTools WebSocket')), {
        once: true,
      });
    });
    const cdp = makeCdp(ws);
    const target = await openTarget(cdp);

    for (const item of cases) {
      const original = await navigateAndMeasure(
        cdp,
        target.sessionId,
        item.originalUrl,
        item.mainSelector,
        item.markerSelector,
      );
      const snapshot = await navigateAndMeasure(
        cdp,
        target.sessionId,
        item.snapshotUrl,
        item.mainSelector,
        item.markerSelector,
      );
      const compared = compareMetrics(item, original, snapshot);
      const entry = {
        id: item.id,
        title: item.title,
        originalUrl: item.originalUrl,
        snapshotUrl: item.snapshotUrl,
        snapshotHtmlBytes: item.snapshotHtmlBytes,
        original,
        snapshot,
        ...compared,
      };
      report.cases.push(entry);
      if (compared.passed) report.passed += 1;
      else report.failed += 1;
      log(
        `${compared.passed ? '[PASS]' : '[FAIL]'} ${item.id} — ${item.title}｜Δbody=${compared.deltas.body}px Δmain=${compared.deltas.main}px Δcenter=${compared.deltas.centerOffset}px（容差 ±${compared.tolerancePx}px）`,
      );
      log(
        `       原页 body=${round(original.bodyWidth)} main=${round(original.mainWidth)} center=${round(original.mainCenterOffset)}${original.markerBackground ? ` marker=${original.markerBackground}` : ''}`,
      );
      log(
        `       快照 body=${round(snapshot.bodyWidth)} main=${round(snapshot.mainWidth)} center=${round(snapshot.mainCenterOffset)}${snapshot.markerBackground ? ` marker=${snapshot.markerBackground}` : ''}`,
      );
      for (const check of compared.checks) {
        if (!check.ok) log(`       ✗ ${check.name}：${check.detail}`);
      }
    }
    log(`[snapshot-layout] 结果：通过 ${report.passed}/${report.cases.length}，失败 ${report.failed}`);
    process.exitCode = report.failed === 0 ? 0 : 1;
  } finally {
    if (args.jsonPath) {
      try {
        await writeFile(args.jsonPath, `${JSON.stringify(report, null, 2)}\n`, 'utf8');
        log(`[snapshot-layout] JSON 已写入：${args.jsonPath}`);
      } catch (error) {
        console.error(`[snapshot-layout] 写入 JSON 失败：${error instanceof Error ? error.message : String(error)}`);
      }
    }
    try {
      ws?.close();
    } catch {
      // ignore
    }
    terminateProcess(browser?.proc);
    await sleep(100);
    if (vite) {
      try {
        await vite.close();
      } catch {
        // ignore
      }
    }
    if (local) {
      try {
        await local.close();
      } catch {
        // ignore
      }
    }
    for (let attempt = 0; attempt < 3; attempt += 1) {
      try {
        await rm(tmpRoot, { recursive: true, force: true });
        break;
      } catch {
        await sleep(150);
      }
    }
  }
}

main().catch((error) => {
  console.error(`[snapshot-layout] 运行失败：${error instanceof Error ? error.stack ?? error.message : String(error)}`);
  process.exitCode = 1;
});
