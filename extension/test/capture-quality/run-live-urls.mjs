#!/usr/bin/env node
/**
 * 公开网址清单一键复跑 / 隔离 Dev 库批量推送。
 *
 * 默认（模式 A · 提取体检）：
 *   1. 读取 test/capture-quality/live-urls.json；
 *   2. 用 ego-browser 逐个打开公开页面，把活页 DOM 与必要的主世界只读状态写到仓库外临时目录；
 *   3. 调用 vitest run test/testset.real.test.ts 产出每站 baseline，并汇总体检报告。
 *
 * 可选（模式 B · --push-dev）：
 *   在模式 A 之外，把提取出的真实文章载荷 POST 到 Fullfold Dev 桥的 /v1/capture。
 *   只允许 47810–47819 端口，且必须显式提供一次性 Dev 桥令牌；绝不触碰正式端口 47800–47809、
 *   用户真实配置目录或任何 Cookie/Token 落盘。
 *
 * 用法：
 *   node test/capture-quality/run-live-urls.mjs [--only <id>] [--out <dir>] [--push-dev]
 *
 * 环境变量（仅 --push-dev 需要）：
 *   FULLFOLD_DEV_BRIDGE_PORT   可选，47810–47819，默认 47810
 *   FULLFOLD_DEV_BRIDGE_TOKEN  必填，Fullfold Dev 桥配对令牌（不落盘、不打印）
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const EXT_DIR = path.resolve(HERE, '../..');
const REPO_DIR = path.resolve(EXT_DIR, '..');
const DEFAULT_LIST = path.join(HERE, 'live-urls.json');
const DEV_PORT_MIN = 47810;
const DEV_PORT_MAX = 47819;

function usage() {
  console.log(`用法：
  node test/capture-quality/run-live-urls.mjs [选项]

选项：
  --only <id>       只处理 live-urls.json 中的某一条
  --out <dir>       输出目录（必须在仓库外；默认创建系统临时目录）
  --list <file>     自定义网址清单（默认 test/capture-quality/live-urls.json）
  --push-dev        抓取并提取后，把文章载荷推送到隔离 Fullfold Dev 桥
  --dev-port <n>    隔离 Dev 桥端口（47810–47819；也可用 FULLFOLD_DEV_BRIDGE_PORT）
  --dev-token <t>   隔离 Dev 桥令牌（也可用 FULLFOLD_DEV_BRIDGE_TOKEN，不落盘不打印）
  -h, --help        显示帮助`);
}

function parseArgs(argv) {
  const opts = { only: '', out: '', list: DEFAULT_LIST, pushDev: false, devPort: '', devToken: '' };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      i += 1;
      if (i >= argv.length) throw new Error(`${arg} 缺少参数值`);
      return argv[i];
    };
    if (arg === '--only') opts.only = next();
    else if (arg === '--out') opts.out = next();
    else if (arg === '--list') opts.list = next();
    else if (arg === '--push-dev') opts.pushDev = true;
    else if (arg === '--dev-port' || arg === '--port') opts.devPort = next();
    else if (arg === '--dev-token' || arg === '--token') opts.devToken = next();
    else if (arg === '-h' || arg === '--help') {
      usage();
      process.exit(0);
    } else {
      throw new Error(`未知参数：${arg}`);
    }
  }
  return opts;
}

function resolveListPath(listArg) {
  const resolved = path.resolve(process.cwd(), listArg);
  const fallback = path.resolve(HERE, listArg);
  if (existsSync(resolved)) return resolved;
  if (existsSync(fallback)) return fallback;
  throw new Error(`找不到网址清单：${listArg}`);
}

function isInsideRepo(target) {
  const rel = path.relative(REPO_DIR, target);
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

function ensureOutsideRepo(outDir) {
  if (isInsideRepo(outDir)) {
    throw new Error(`输出目录必须位于仓库外（避免把真实抓取产物写进 git 跟踪区）：${outDir}`);
  }
}

function resolveDevConfig(opts) {
  const rawPort = String(opts.devPort || process.env.FULLFOLD_DEV_BRIDGE_PORT || '47810').trim();
  const port = Number.parseInt(rawPort, 10);
  if (!Number.isInteger(port) || String(port) !== rawPort) {
    throw new Error(`Dev 桥端口无效：${rawPort}`);
  }
  if (port < DEV_PORT_MIN || port > DEV_PORT_MAX) {
    throw new Error(`只允许连接隔离 Fullfold Dev 桥端口 ${DEV_PORT_MIN}–${DEV_PORT_MAX}，拒绝端口 ${port}`);
  }
  const token = String(opts.devToken || process.env.FULLFOLD_DEV_BRIDGE_TOKEN || '').trim();
  if (!token) {
    throw new Error('--push-dev 需要一次性 Dev 桥令牌：请设置 FULLFOLD_DEV_BRIDGE_TOKEN 或传 --dev-token（不要写进仓库）');
  }
  return { port, token };
}

function buildEgoCaptureScript(items, outDir) {
  return `
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";

const items = ${JSON.stringify(items)};
const outRoot = ${JSON.stringify(outDir)};
const task = await taskSpace("fullfold-live-urls-" + Date.now());
const page = task.page("p1");
const results = [];

const GATE_RE = /(captcha|验证您是人类|安全验证|滑块验证|just a moment|access denied|请先登录|登录\\s*[\\/|]?\\s*注册|登录后查看|扫码登录|unusual traffic|verify you are human|robot check|attention required|security check|请完成验证|请解决以下难题|请在微信客户端打开)/i;

function readMainWorld(platform) {
  try {
    if (platform === "xiaohongshu") {
      const match = location.pathname.match(/\\/(?:explore|discovery\\/item)\\/([0-9a-f]{16,32})/i);
      const noteId = match ? match[1] : "";
      const state = window.__INITIAL_STATE__;
      const map = state && state.note ? state.note.noteDetailMap : null;
      const entry = noteId && map ? map[noteId] : undefined;
      const note = entry && entry.note ? entry.note : null;
      if (note && note.noteId && String(note.noteId) !== noteId) return { noteId, entry: null, video: null };
      let video = null;
      const rawVideo = note && note.video;
      if (rawVideo) {
        const media = rawVideo.media || {};
        const stream = media.stream || {};
        const pick = (codec) => (Array.isArray(stream[codec]) ? stream[codec][0] : undefined);
        const h264 = pick("h264");
        const direct = media.video || {};
        const capa = rawVideo.capa || {};
        video = {
          masterUrl: (h264 && h264.masterUrl) || (pick("h265") && pick("h265").masterUrl) || (pick("av1") && pick("av1").masterUrl) || null,
          duration: capa.duration ?? direct.duration ?? (h264 && h264.duration) ?? null,
          width: direct.width ?? (h264 && h264.width) ?? null,
          height: direct.height ?? (h264 && h264.height) ?? null,
        };
      }
      return JSON.parse(JSON.stringify({ noteId, entry: note, video }));
    }
    if (platform === "bilibili") {
      const state = window.__INITIAL_STATE__;
      let opusPubTs = null;
      const modules = state && state.detail ? state.detail.modules : null;
      if (Array.isArray(modules)) {
        for (const module of modules) {
          const author = module && module.module_author;
          if (author && author.pub_ts) {
            opusPubTs = author.pub_ts;
            break;
          }
        }
      }
      const readInfo = state ? state.readInfo : null;
      const readPubTs = readInfo ? (readInfo.publish_time ?? readInfo.publish_time_text ?? null) : null;
      const vd = state ? state.videoData : null;
      let video = null;
      if (vd) {
        const owner = vd.owner || {};
        const dimension = vd.dimension || {};
        video = {
          bvid: vd.bvid ?? null,
          title: vd.title ?? null,
          pic: vd.pic ?? null,
          desc: vd.desc ?? null,
          pubdate: vd.pubdate ?? null,
          duration: vd.duration ?? null,
          width: dimension.width ?? null,
          height: dimension.height ?? null,
          author: owner.name ?? null,
        };
      }
      return JSON.parse(JSON.stringify({ opusPubTs, readPubTs, video }));
    }
    if (platform === "wechat") {
      const cgi = window.cgiData ?? window.cgiDataNew ?? {};
      const pictures = window.picture_page_info_list ?? cgi.picture_page_info_list ?? null;
      return JSON.parse(JSON.stringify({
        msg_title: window.msg_title ?? null,
        msg_desc: window.msg_desc ?? null,
        msg_cdn_url: window.msg_cdn_url ?? null,
        nickname: window.nickname ?? null,
        author: window.author ?? null,
        ct: window.ct ?? window.oriCreateTime ?? window.create_time ?? cgi.ori_create_time ?? null,
        msg_link: window.msg_link ?? null,
        item_show_type: window.item_show_type ?? cgi.item_show_type ?? null,
        picture_page_info_list: pictures,
      }));
    }
  } catch (error) {
    return null;
  }
  return null;
}

for (const item of items) {
  let finalUrl = item.url;
  let title = "";
  let textPreview = "";
  try {
    try {
      await page.goto(item.url, { timeout: 35000 });
    } catch (error) {
      console.log("GOTO_WARN", item.id, String((error && error.message) || error).slice(0, 120));
    }
    await page.waitForTimeout(5000);
    const data = await page.evaluate(() => ({
      url: location.href,
      title: document.title,
      textPreview: (document.body ? document.body.innerText : "").replace(/\\s+/g, " ").trim().slice(0, 600),
      textLen: (document.body ? document.body.innerText : "").trim().length,
      imgCount: document.querySelectorAll("img").length,
      html: document.documentElement ? document.documentElement.outerHTML : "",
    }));
    finalUrl = data.url;
    title = data.title;
    textPreview = data.textPreview;
    if (GATE_RE.test(data.title + " " + data.textPreview) || data.textLen < 120 || !data.html) {
      const reason = GATE_RE.test(data.title + " " + data.textPreview) ? "验证码/登录墙/反爬提示" : "页面正文过短或未加载";
      results.push({ id: item.id, platform: item.platform, status: "skipped-gated", url: finalUrl, title: title.slice(0, 120), reason, textLen: data.textLen });
      console.log("SKIP", item.id, reason, finalUrl);
      continue;
    }
    const dir = path.join(outRoot, "cases", item.id);
    await mkdir(path.join(dir, "baseline"), { recursive: true });
    await writeFile(path.join(dir, "page.html"), "<!doctype html>\\n" + data.html, "utf8");
    await writeFile(path.join(dir, "meta.json"), JSON.stringify({
      id: item.id,
      platform: item.platform,
      sourceUrl: finalUrl,
      pageTitle: title,
      capturedAt: new Date().toISOString(),
      capturedIn: "ego-browser",
      scenario: (item.check || []).join("；"),
      authorization: "public live-urls list; capture stored outside repository for local extraction health check",
    }, null, 2), "utf8");
    const mw = await page.evaluate(readMainWorld, item.platform);
    if (mw && typeof mw === "object" && Object.keys(mw).length > 0) {
      await writeFile(path.join(dir, "main-world.json"), JSON.stringify(mw, null, 2), "utf8");
    }
    results.push({ id: item.id, platform: item.platform, status: "captured", url: finalUrl, title: title.slice(0, 120), textLen: data.textLen, imgCount: data.imgCount });
    console.log("CAPTURED", item.id, finalUrl, "imgs=" + data.imgCount);
  } catch (error) {
    results.push({ id: item.id, platform: item.platform, status: "error", url: finalUrl, title: title.slice(0, 120), error: String((error && error.message) || error).slice(0, 200) });
    console.log("ERROR", item.id, String((error && error.message) || error).slice(0, 160));
  }
}

await task.finish({ keep: [] });
console.log("EGO_LIVE_RESULT " + JSON.stringify(results));
`;
}

function runEgoCapture(items, outDir) {
  const script = buildEgoCaptureScript(items, outDir);
  const bin = process.env.EGO_BROWSER_BIN || 'ego-browser';
  const res = spawnSync(bin, ['nodejs'], {
    input: script,
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  const out = `${res.stdout ?? ''}\n${res.stderr ?? ''}`;
  if (res.error) throw new Error(`无法启动 ego-browser：${res.error.message}`);
  const marker = out.split(/\r?\n/).reverse().find((line) => line.startsWith('EGO_LIVE_RESULT '));
  if (!marker) {
    const tail = out.trim().split(/\r?\n/).slice(-12).join('\n');
    throw new Error(`ego-browser 未返回抓取结果（退出码 ${res.status}）：\n${tail}`);
  }
  return JSON.parse(marker.slice('EGO_LIVE_RESULT '.length));
}

function runExtractionCheck(outDir) {
  const vitestEntry = path.join(EXT_DIR, 'node_modules', 'vitest', 'vitest.mjs');
  const res = spawnSync(
    process.execPath,
    [vitestEntry, 'run', 'test/testset.real.test.ts'],
    {
      cwd: EXT_DIR,
      env: {
        ...process.env,
        FULLFOLD_TESTSET_DIR: outDir,
        FULLFOLD_TESTSET_WRITE_BASELINE: '1',
      },
      encoding: 'utf8',
      maxBuffer: 64 * 1024 * 1024,
    },
  );
  return {
    exitCode: res.status ?? 1,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
  };
}

function readJsonIfExists(file) {
  if (!existsSync(file)) return null;
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

function summarize(outDir, captureResults, vitestResult) {
  const rows = [];
  for (const capture of captureResults) {
    const base = path.join(outDir, 'cases', capture.id);
    const meta = readJsonIfExists(path.join(base, 'meta.json'));
    const baseline = readJsonIfExists(path.join(base, 'baseline', 'result.json'));
    const row = {
      id: capture.id,
      platform: capture.platform,
      status: capture.status,
      url: capture.url || meta?.sourceUrl || '',
      pageTitle: meta?.pageTitle || capture.title || '',
      reason: capture.reason || capture.error || '',
      extraction: null,
    };
    if (baseline) {
      row.extraction = baseline.ok === false
        ? { ok: false, error: baseline.error }
        : {
            ok: true,
            title: baseline.title,
            author: baseline.author,
            publishedAt: baseline.published_at,
            authorAvatarUrl: baseline.authorAvatarUrl ?? null,
            wordCount: baseline.wordCount,
            inlineImages: baseline.inlineImages?.length ?? 0,
            videos: baseline.videos?.length ?? 0,
            hasSnapshot: Boolean(baseline.hasSnapshot),
          };
    } else if (capture.status === 'captured') {
      row.extraction = { ok: false, error: '未生成 baseline/result.json' };
    }
    rows.push(row);
  }
  return {
    generatedAt: new Date().toISOString(),
    outDir,
    vitest: vitestResult
      ? { exitCode: vitestResult.exitCode }
      : null,
    rows,
  };
}

function renderReport(summary) {
  const lines = [];
  lines.push('# 公开网址提取体检报告', '');
  lines.push(`- 生成时间：${summary.generatedAt}`);
  lines.push(`- 输出目录：${summary.outDir}`);
  if (summary.vitest) lines.push(`- testset.real.test.ts 退出码：${summary.vitest.exitCode}`);
  lines.push('', '| 站点 | 平台 | 抓取状态 | 提取 | 标题 | 作者 | 日期 | 头像 | 字数 | 图 | 视频 | 快照 |');
  lines.push('|---|---|---|---|---|---|---|---|---|---|---|---|---|');
  for (const row of summary.rows) {
    const ex = row.extraction;
    const ok = ex ? (ex.ok ? '通过' : `失败：${ex.error ?? ''}`) : row.reason || row.status;
    const cell = (value) => String(value ?? '').replace(/\|/g, '\\|').replace(/\s+/g, ' ').slice(0, 80);
    lines.push(`| ${row.id} | ${row.platform} | ${row.status} | ${cell(ok)} | ${cell(ex?.title)} | ${cell(ex?.author)} | ${cell(ex?.publishedAt)} | ${ex?.authorAvatarUrl ? '有' : '无'} | ${ex?.wordCount ?? ''} | ${ex?.inlineImages ?? ''} | ${ex?.videos ?? ''} | ${ex?.hasSnapshot ? '有' : '无'} |`);
  }
  if (summary.pushDev) {
    lines.push('', '## 隔离 Dev 库推送', '');
    lines.push(`- 端口：${summary.pushDev.port}（仅 47810–47819）`);
    lines.push('', '| 站点 | 结果 | 新增 | 重复 | 失败 | 说明 |');
    lines.push('|---|---|---|---|---|---|');
    for (const item of summary.pushDev.items) {
      lines.push(`| ${item.id} | ${item.status} | ${item.accepted ?? ''} | ${item.duplicates ?? ''} | ${item.failed ?? ''} | ${String(item.detail ?? '').replace(/\|/g, '\\|').slice(0, 120)} |`);
    }
  }
  return `${lines.join('\n')}\n`;
}

async function pushToDev(outDir, captureResults, port, token) {
  const { createServer } = await import('vite');
  const { JSDOM } = await import('jsdom');
  const base = `http://127.0.0.1:${port}`;
  const healthRes = await fetch(`${base}/v1/health`, { signal: AbortSignal.timeout(3000) }).catch(() => null);
  if (!healthRes || !healthRes.ok) throw new Error(`无法连接隔离 Dev 桥 127.0.0.1:${port}/v1/health`);
  const health = await healthRes.json().catch(() => null);
  if (!health || health.app !== 'fullfold') throw new Error('目标端口不是 Fullfold 桥');
  if (health.edition === 'release') throw new Error('目标端口是正式版桥，拒绝推送；只允许隔离 Dev 桥 47810–47819');
  if (!health.library) throw new Error('Fullfold Dev 尚未打开图库，请先在 Dev 窗口打开或新建测试图库');

  const server = await createServer({
    root: EXT_DIR,
    server: { middlewareMode: true },
    appType: 'custom',
    logLevel: 'error',
  });
  const items = [];
  try {
    const articleModule = await server.ssrLoadModule('/src/lib/article.ts');
    const payloadModule = await server.ssrLoadModule('/src/lib/payload.ts');
    for (const capture of captureResults) {
      if (capture.status !== 'captured') {
        items.push({ id: capture.id, status: capture.status, detail: capture.reason || capture.error || '未抓取' });
        continue;
      }
      const dir = path.join(outDir, 'cases', capture.id);
      const meta = readJsonIfExists(path.join(dir, 'meta.json'));
      const mainWorld = readJsonIfExists(path.join(dir, 'main-world.json'));
      let article = null;
      try {
        const html = readFileSync(path.join(dir, 'page.html'), 'utf8');
        const dom = new JSDOM(html, {
          url: meta.sourceUrl,
          runScripts: 'outside-only',
          pretendToBeVisual: true,
        });
        const win = dom.window;
        try {
          win.scrollTo = () => undefined;
        } catch {
          // 个别 jsdom 版本只读，忽略。
        }
        // Vite SSR 跑在纯 Node 环境；补齐 Defuddle / 快照会用到的浏览器全局，
        // 保证推送前提取与 jsdom Vitest 环境口径一致。
        globalThis.window = win;
        globalThis.document = win.document;
        for (const key of ['Node', 'Element', 'HTMLElement', 'DOMParser', 'CSSRule', 'MutationObserver', 'NodeFilter']) {
          if (win[key]) globalThis[key] = win[key];
        }
        if (typeof win.getComputedStyle === 'function') {
          globalThis.getComputedStyle = win.getComputedStyle.bind(win);
        }
        const extracted = await articleModule.extractArticleFromLiveDocumentAsync(
          win.document,
          win,
          { expandThread: false, siteMainWorld: mainWorld ?? null, rasterizeSvg: async () => null },
        );
        if (!extracted.ok) {
          items.push({ id: capture.id, status: 'extract-failed', detail: extracted.error });
          continue;
        }
        article = extracted.article;
      } catch (error) {
        items.push({ id: capture.id, status: 'extract-failed', detail: String(error?.message || error).slice(0, 200) });
        continue;
      }
      let payload;
      try {
        payload = payloadModule.buildExtractedArticlePayload(
          article,
          { url: meta.sourceUrl, title: meta.pageTitle },
          { url: meta.sourceUrl, title: meta.pageTitle },
          {},
        );
        const limitError = payloadModule.checkPayloadLimits(payload);
        if (limitError) {
          items.push({ id: capture.id, status: 'payload-rejected', detail: limitError });
          continue;
        }
      } catch (error) {
        items.push({ id: capture.id, status: 'payload-failed', detail: String(error?.message || error).slice(0, 200) });
        continue;
      }
      try {
        const res = await fetch(`${base}/v1/capture`, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            Authorization: `Bearer ${token}`,
            'X-Fullfold-Client': 'extension',
            'X-Fullfold-Browser': 'chrome',
          },
          body: JSON.stringify(payload),
          signal: AbortSignal.timeout(180_000),
        });
        const body = await res.json().catch(() => null);
        if (!res.ok) {
          items.push({ id: capture.id, status: `http-${res.status}`, detail: body?.error || body?.message || '桥返回错误' });
          continue;
        }
        items.push({
          id: capture.id,
          status: 'pushed',
          accepted: body?.accepted ?? 0,
          duplicates: body?.duplicates ?? 0,
          failed: Array.isArray(body?.failed) ? body.failed.length : 0,
          detail: Array.isArray(body?.failed) && body.failed.length > 0
            ? `失败示例：${String(body.failed[0]?.url ?? '').slice(0, 60)} (${body.failed[0]?.reason ?? ''})`
            : '',
          items: Array.isArray(body?.items) ? body.items.length : 0,
        });
      } catch (error) {
        items.push({ id: capture.id, status: 'push-failed', detail: String(error?.message || error).slice(0, 200) });
      }
    }
  } finally {
    await server.close();
  }
  return { port, items };
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  let devConfig = null;
  if (opts.pushDev) {
    try {
      devConfig = resolveDevConfig(opts);
    } catch (error) {
      console.error(String(error.message || error));
      usage();
      process.exit(2);
    }
  }
  const listPath = resolveListPath(opts.list);
  const list = JSON.parse(readFileSync(listPath, 'utf8'));
  let items = Array.isArray(list.urls) ? list.urls : [];
  if (opts.only) {
    items = items.filter((item) => item.id === opts.only);
    if (items.length === 0) throw new Error(`live-urls.json 中没有 id=${opts.only}`);
  }
  if (items.length === 0) throw new Error('live-urls.json 中没有可用网址');

  const outDir = opts.out
    ? path.resolve(process.cwd(), opts.out)
    : mkdtempSync(path.join(tmpdir(), 'fullfold-live-urls-'));
  ensureOutsideRepo(outDir);
  mkdirSync(outDir, { recursive: true });
  console.log(`输出目录：${outDir}`);
  console.log(`清理提示：验收完成后可直接删除该临时目录。`);

  console.log(`抓取 ${items.length} 个公开网址…`);
  const captureResults = runEgoCapture(items, outDir);
  writeFileSync(path.join(outDir, 'capture-results.json'), `${JSON.stringify(captureResults, null, 2)}\n`, 'utf8');
  for (const row of captureResults) {
    console.log(`- ${row.id}: ${row.status}${row.reason ? `（${row.reason}）` : ''}`);
  }

  console.log('运行 testset.real.test.ts 产出 baseline 与提取体检…');
  const vitestResult = runExtractionCheck(outDir);
  if (vitestResult.stdout) console.log(vitestResult.stdout);
  if (vitestResult.stderr) console.error(vitestResult.stderr);

  const summary = summarize(outDir, captureResults, vitestResult);
  let pushExit = 0;
  if (opts.pushDev && devConfig) {
    console.log(`推送载荷到隔离 Fullfold Dev 桥 127.0.0.1:${devConfig.port}…`);
    try {
      summary.pushDev = await pushToDev(outDir, captureResults, devConfig.port, devConfig.token);
      for (const item of summary.pushDev.items) {
        console.log(`  push ${item.id}: ${item.status}${item.detail ? `（${item.detail}）` : ''}`);
        if (item.status !== 'pushed' && item.status !== 'skipped-gated') pushExit = 1;
      }
    } catch (error) {
      pushExit = 1;
      summary.pushDev = { port: devConfig.port, error: String(error?.message || error), items: [] };
      console.error(`推送失败：${summary.pushDev.error}`);
    }
  }

  const reportPath = path.join(outDir, 'report.md');
  const summaryPath = path.join(outDir, 'summary.json');
  writeFileSync(reportPath, renderReport(summary), 'utf8');
  writeFileSync(summaryPath, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
  console.log(`体检报告：${reportPath}`);
  console.log(`结构化汇总：${summaryPath}`);
  for (const row of summary.rows) {
    const ex = row.extraction;
    const stateText = row.status !== 'captured'
      ? row.status
      : ex?.ok
        ? '提取通过'
        : `提取失败：${ex?.error ?? '未知'}`;
    console.log(`  ${row.id}: ${stateText}`);
  }
  if (vitestResult.exitCode !== 0) {
    console.error('提示：部分网址提取失败或测试未通过，请查看上面的 vitest 输出与 report.md。');
    process.exit(1);
  }
  if (pushExit !== 0) process.exit(1);
}

main().catch((error) => {
  console.error(`执行失败：${error?.stack || error}`);
  process.exit(1);
});
