// 真扩展入口离线样本联调（纯后台、无窗口、隔离 Chromium + 隔离真实桥/临时图库）：
// - 复用 extension-v9-popup 的 headless Chrome + CDP Extensions.loadUnpacked + sandbox-exec 网络白名单办法；
// - 扩展取当前工作树 extension/dist 真实构建产物，桥取当前工作树 cargo build --example bridge_harness --locked；
// - 两站样本来自同目录 x-fixtures.ts / xhs-fixtures.ts，仅把 URL 重写到本地 127.0.0.1 端口与宿主映射；
// - Chrome 与 bridge_harness 都被 sandbox-exec 限制只能访问 localhost:5177（本地样本/合成图）与
//   localhost:47810（仅扩展探测 Dev 端口的转发器到随机端口隔离桥），不碰正式端口/真实图库/外网；
// - 逐个样本从真实 popup 主按钮进入后台 save-task → extract-page.js → 隔离桥 → 隔离核心库，
//   直接读取落盘 item.json / content.md / snapshot.html / files 校验期望，并记录成功与失败反馈。
//
// 运行方式（先确保 extension/dist 与 target/debug/examples/bridge_harness 已构建）：
//   node --experimental-strip-types extension/test/capture-quality/real-entry.e2e.mjs
//
// 环境变量可选：
//   FULLFOLD_REAL_ENTRY_EVIDENCE  证据输出目录（默认 .skill-work/real-entry-e2e/evidence）
//   FULLFOLD_REAL_ENTRY_HARNESS   bridge_harness 路径（默认 target/debug/examples/bridge_harness）
//   FULLFOLD_REAL_ENTRY_EXT       extension/dist 路径（默认 extension/dist）
//   FULLFOLD_CHROME               Chrome 可执行文件路径
//   FULLFOLD_REAL_ENTRY_DEV_PORT  隔离转发器优先使用的 Dev 端口（47810–47819，默认 47810；占用时自动选空闲端口）

import http from 'node:http';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import {
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  rm,
  stat,
  writeFile,
} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { deflateSync } from 'node:zlib';
import { JSDOM } from 'jsdom';

import * as XF from './x-fixtures.ts';
import * as XHSF from './xhs-fixtures.ts';
import { CAPTURE_QUALITY_SCENARIOS } from './scenarios.ts';
import {
  evidenceIdentifierFinding,
  localUserIdentifiers,
  privacyIdentifierFinding,
} from './privacy-identifiers.mjs';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const EXTENSION_DIR = path.resolve(SCRIPT_DIR, '../..');
const REPO_ROOT = path.resolve(EXTENSION_DIR, '..');
const LOCAL_USER_IDENTIFIERS = localUserIdentifiers(REPO_ROOT);
const EXT = process.env.FULLFOLD_REAL_ENTRY_EXT || path.join(EXTENSION_DIR, 'dist');
const HARNESS =
  process.env.FULLFOLD_REAL_ENTRY_HARNESS ||
  path.join(REPO_ROOT, 'target/debug/examples/bridge_harness');
const EVIDENCE =
  process.env.FULLFOLD_REAL_ENTRY_EVIDENCE ||
  path.join(REPO_ROOT, '.skill-work/real-entry-e2e/evidence');
const AUTH_LIST = path.join(SCRIPT_DIR, 'real-network-authorized.json');
const CHROME =
  process.env.FULLFOLD_CHROME ||
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
let DEV_PORT = 47810;
const SAMPLE_PORT = 5177;
const CODE = '314159';

const startedAt = new Date().toISOString();
const logs = [];
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
function log(...args) {
  const line = `[${new Date().toISOString()}] ${args.join(' ')}`;
  console.log(line);
  logs.push(line);
}
function sha256(data) {
  return createHash('sha256').update(data).digest('hex');
}

/* ------------------------------------------------------------------ */
/* 合成 PNG（每个图名固定颜色，确保 sha256 与顺序可核对）               */
/* ------------------------------------------------------------------ */

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, 'ascii');
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, crc]);
}

/** 8×8 纯色 RGBA PNG，alpha 255（避免被核心当作全透明占位图丢弃）。 */
function makePng(key) {
  const digest = createHash('sha256').update(key).digest();
  const r = 16 + (digest[0] % 224);
  const g = 16 + (digest[1] % 224);
  const b = 16 + (digest[2] % 224);
  const size = 8;
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const row = Buffer.alloc(1 + size * 4);
  row[0] = 0;
  for (let x = 0; x < size; x += 1) {
    row[1 + x * 4] = r;
    row[2 + x * 4] = g;
    row[3 + x * 4] = b;
    row[4 + x * 4] = 255;
  }
  const raw = Buffer.concat(Array.from({ length: size }, () => row));
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(raw)),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

const imageCache = new Map();
function imageInfo(key) {
  let entry = imageCache.get(key);
  if (!entry) {
    const png = makePng(key);
    const digest = sha256(png);
    entry = { png, sha256: digest, rel: `files/inline/${digest.slice(0, 8)}.png` };
    imageCache.set(key, entry);
  }
  return entry;
}

function xImageInfo(name) {
  return imageInfo(`x:${name}`);
}
function xhsImageInfo(name) {
  return imageInfo(`xhs:${name}`);
}

/* ------------------------------------------------------------------ */
/* 离线样本 → 本地 HTTP 真页面（保留两站 DOM 与 URL 语义）               */
/* ------------------------------------------------------------------ */

function withSamplePort(urlString) {
  const u = new URL(urlString);
  u.protocol = 'http:';
  u.port = String(SAMPLE_PORT);
  return u.href;
}

function cleanXhsUrl(raw) {
  const u = new URL(raw);
  for (const key of Array.from(u.searchParams.keys())) {
    if (
      /^(?:xsec(?:_[a-z0-9]+)?|utm_[a-z0-9_]+|share.*|appuid|apptime|app_share.*|feature|channel_type|parent_page_channel_type|author_share|red_?id|xhsshare|track_id|source|type|from|token|.*_token)$/i.test(
        key,
      )
    ) {
      u.searchParams.delete(key);
    }
  }
  return u.href;
}

/** 本地 E2E 样本 URL：去掉 token 类查询参数，仅保留 xsec_source 等供来源清洗断言，落盘 item.json 不携带 token 字段。 */
function sanitizedXhsPageUrl(raw) {
  const u = new URL(withSamplePort(raw));
  for (const key of Array.from(u.searchParams.keys())) {
    if (/token/i.test(key)) u.searchParams.delete(key);
  }
  return u.href;
}

function rewriteXHtml(html) {
  return html
    .replace(/https:\/\/pbs\.twimg\.com\//g, `http://pbs.twimg.com:${SAMPLE_PORT}/`)
    .replace(/https:\/\/abs\.twimg\.com\//g, `http://abs.twimg.com:${SAMPLE_PORT}/`);
}

const XHS_MEDIA_RE = /(?:https?:)?\/\/sns-webpic-qc\.xhscdn\.com\//g;
function rewriteXhsString(value) {
  return value.replace(XHS_MEDIA_RE, `http://127.0.0.1:${SAMPLE_PORT}/img/xhs/`);
}
function rewriteXhsDeep(value) {
  if (typeof value === 'string') return rewriteXhsString(value);
  if (Array.isArray(value)) return value.map(rewriteXhsDeep);
  if (value && typeof value === 'object') {
    return Object.fromEntries(
      Object.entries(value).map(([key, item]) => [key, rewriteXhsDeep(item)]),
    );
  }
  return value;
}

function injectMainWorld(html, mainWorld) {
  if (!mainWorld) return html;
  const note = { noteId: mainWorld.noteId, ...mainWorld.entry };
  const state = { note: { noteDetailMap: { [mainWorld.noteId]: { note } } } };
  const script = `<script>window.__INITIAL_STATE__=${JSON.stringify(state).replace(
    /</g,
    '\\u003c',
  )};</script>`;
  return html.replace('</body>', `${script}</body>`);
}

function localXhsUrl(name) {
  return `http://127.0.0.1:${SAMPLE_PORT}/img/xhs/${name}`;
}

const PARTIAL_NOTE_ID = '6710a1b2c3d4e5f60718293f';
const PARTIAL_TITLE = '多图部分失败反馈';
const PARTIAL_DESC = '四张图中有一张取不到，其余仍应入库并明确提示失败数量。\n#样例[话题]#';
const PARTIAL_DESC_CLEAN = '四张图中有一张取不到，其余仍应入库并明确提示失败数量。\n#样例';
const PARTIAL_IMAGE_NAMES = [
  'order-one.jpg',
  'order-two-dft.jpg',
  'order-three.jpg',
  'missing-order-four.jpg',
];
const PARTIAL_MISSING_URL = localXhsUrl('missing-order-four.jpg');

function buildPartialFixture() {
  const slides = PARTIAL_IMAGE_NAMES.map((name, index) => ({
    index,
    src: localXhsUrl(name),
  }));
  const html = XHSF.buildXhsNotePage({
    title: PARTIAL_TITLE,
    desc: PARTIAL_DESC_CLEAN,
    tags: ['样例'],
    slides,
  });
  const mainWorld = {
    noteId: PARTIAL_NOTE_ID,
    entry: {
      title: PARTIAL_TITLE,
      desc: PARTIAL_DESC,
      user: { nickname: 'Alice' },
      time: 1725600000000,
      tagList: [{ name: '样例' }],
      imageList: PARTIAL_IMAGE_NAMES.map((name) => ({ urlDefault: localXhsUrl(name) })),
    },
  };
  const pageUrl = `http://www.xiaohongshu.com:${SAMPLE_PORT}/explore/${PARTIAL_NOTE_ID}`;
  return { pageUrl, html: injectMainWorld(html, mainWorld), mainWorld };
}

function buildScenarios() {
  const partial = buildPartialFixture();
  return [
    {
      id: 'x-single-multi-image',
      catalogId: 'x-single-multi-image',
      platform: 'x',
      title: 'X 单帖多图',
      expectedLabel: '保存文章',
      pageUrl: withSamplePort(XF.X_SINGLE_URL),
      html: rewriteXHtml(XF.buildXSingleMultiImagePage()),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存文章',
        title: XF.X_SINGLE_TEXT,
        author: XF.X_SINGLE_AUTHOR,
        publishedAt: XF.X_SINGLE_PUBLISHED,
        sourceUrl: withSamplePort(XF.X_SINGLE_URL),
        bodyTokens: [XF.X_SINGLE_TEXT],
        excluded: ['X 顶栏导航', '侧栏推荐内容', '登录 X', '单帖下的网友评论不应进入正文', 'profile_images', 'emoji'],
        markdownImages: ['SingleA', 'SingleB', 'SingleC', 'SingleD'],
        snapshotImages: ['SingleA', 'SingleB', 'SingleC', 'SingleD'],
        imageCount: 4,
      },
    },
    {
      id: 'x-quote-media-attribution',
      catalogId: 'x-quote-media-attribution',
      platform: 'x',
      title: 'X 引用图文归属',
      expectedLabel: '保存文章',
      pageUrl: withSamplePort(XF.X_QUOTE_URL),
      html: rewriteXHtml(XF.buildXQuoteAttributionPage()),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存文章',
        title: XF.X_QUOTE_TEXT,
        author: XF.X_QUOTE_AUTHOR,
        publishedAt: XF.X_QUOTE_PUBLISHED,
        sourceUrl: withSamplePort(XF.X_QUOTE_URL),
        bodyTokens: [
          XF.X_QUOTE_TEXT,
          '引用正文：两张引用图跟着引用块走。',
          '> **引用 Bob (@bob)** · 2026-12-05 · [查看原帖](http://x.com:5177/bob/status/8000)',
        ],
        excluded: ['X 顶栏导航', '侧栏推荐内容', '网友评论不应进入引用或正文', 'profile_images'],
        markdownImages: ['MainA', 'MainB', 'QuoteA', 'QuoteB'],
        snapshotImages: ['MainA', 'MainB', 'QuoteA', 'QuoteB'],
        imageCount: 4,
      },
    },
    {
      id: 'x-thread-truncation',
      catalogId: 'x-thread-truncation',
      platform: 'x',
      title: 'X 长串与截断',
      expectedLabel: '保存文章',
      pageUrl: withSamplePort(XF.X_THREAD_URL),
      html: rewriteXHtml(XF.buildXThreadTruncationPage()),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存文章',
        title: XF.X_THREAD_TITLE,
        author: XF.X_THREAD_AUTHOR,
        publishedAt: XF.X_THREAD_PUBLISHED,
        sourceUrl: withSamplePort(XF.X_THREAD_URL),
        bodyTokens: ['**1 / 30**', '**15 / 30**', '**30 / 30**', '引用正文：只属于第 15 条。'],
        excluded: ['第 31 条：超出上限不应进入正文或快照', 'ThreadOverflow', '网友评论：不应拼进长串', '31 / 30', 'X 顶栏导航'],
        markdownImages: ['Thread1A', 'Thread1B', 'Thread10', 'ThreadQuote15', 'Thread30'],
        snapshotImages: ['Thread1A', 'Thread1B', 'Thread10', 'ThreadQuote15', 'Thread30'],
        imageCount: 5,
      },
    },
    {
      id: 'x-article-longform',
      catalogId: 'x-article-longform',
      platform: 'x',
      title: 'X 长文章',
      expectedLabel: '保存文章',
      pageUrl: withSamplePort(XF.X_ARTICLE_URL),
      html: rewriteXHtml(XF.buildXArticleLongformPage()),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存文章',
        title: XF.X_ARTICLE_TITLE,
        author: 'Alice (@alice)',
        publishedAt: XF.X_ARTICLE_PUBLISHED,
        sourceUrl: withSamplePort(XF.X_ARTICLE_URL),
        bodyTokens: [
          '开篇段落：把长文章完整收进本地。',
          '## 一、保留结构',
          '- 列表项一：标题只出现一次',
          XF.X_ARTICLE_CODE,
          'pbs.twimg.com/media/NotAnImage?format=jpg',
          XF.X_ARTICLE_QUOTE_HEADER,
          '文内引用的观点：保留引用块。',
        ],
        excluded: ['Copy', 'window.evil', 'X 顶栏导航', '侧栏推荐内容', '评论区噪音', '登录 X', 'profile_images'],
        markdownImages: ['ArticleCover', 'InnerA', 'InnerB', 'QuotePost'],
        snapshotImages: ['ArticleCover', 'InnerA', 'InnerB', 'QuotePost'],
        imageCount: 4,
      },
    },
    {
      id: 'xhs-single-image',
      catalogId: 'xhs-single-image',
      platform: 'xiaohongshu',
      title: '小红书单图',
      expectedLabel: '保存小红书笔记',
      pageUrl: sanitizedXhsPageUrl(XHSF.XHS_SINGLE_URL),
      html: injectMainWorld(
        rewriteXhsString(XHSF.buildXhsSinglePage()),
        rewriteXhsDeep(XHSF.buildXhsSingleMainWorld()),
      ),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存小红书笔记',
        title: XHSF.XHS_SINGLE_TITLE,
        author: 'Alice',
        publishedAt: '2024-09-06',
        sourceUrl: cleanXhsUrl(sanitizedXhsPageUrl(XHSF.XHS_SINGLE_URL)),
        bodyTokens: [XHSF.XHS_SINGLE_CLEAN_DESC, '#散步'],
        excluded: ['评论区噪音', '推荐流噪音', '登录弹窗噪音', '侧边导航噪音', 'comment-noise', '1.2 万赞', '点赞按钮'],
        markdownImages: ['single-one.jpg'],
        snapshotImages: ['single-one.jpg'],
        imageCount: 1,
      },
    },
    {
      id: 'xhs-multi-image-order-missing',
      catalogId: 'xhs-multi-image-order-missing',
      platform: 'xiaohongshu',
      title: '小红书多图顺序与缺图',
      expectedLabel: '保存小红书笔记',
      pageUrl: sanitizedXhsPageUrl(XHSF.XHS_MULTI_URL),
      html: injectMainWorld(
        rewriteXhsString(XHSF.buildXhsMultiMainWorldPage()),
        rewriteXhsDeep(XHSF.buildXhsMultiMainWorld()),
      ),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存小红书笔记',
        title: XHSF.XHS_MULTI_TITLE,
        author: 'Alice',
        publishedAt: '2024-09-06',
        sourceUrl: cleanXhsUrl(sanitizedXhsPageUrl(XHSF.XHS_MULTI_URL)),
        bodyTokens: [XHSF.XHS_MULTI_CLEAN_DESC, '#样例'],
        excluded: [
          'order-prv-only-ignored',
          'order-two-low',
          '评论区噪音',
          '推荐流噪音',
          '登录弹窗噪音',
          '侧边导航噪音',
          'comment-noise',
          'swiper-slide-duplicate',
        ],
        markdownImages: ['order-one.jpg', 'order-two-dft.jpg', 'order-three.jpg', 'order-four-pre.jpg'],
        snapshotImages: ['order-one.jpg', 'order-two-dft.jpg', 'order-three.jpg', 'order-four-pre.jpg'],
        imageCount: 4,
      },
    },
    {
      id: 'xhs-untitled',
      catalogId: 'xhs-untitled',
      platform: 'xiaohongshu',
      title: '小红书无标题',
      expectedLabel: '保存小红书笔记',
      pageUrl: sanitizedXhsPageUrl(XHSF.XHS_UNTITLED_URL),
      html: injectMainWorld(
        rewriteXhsString(XHSF.buildXhsUntitledPage()),
        rewriteXhsDeep(XHSF.buildXhsUntitledMainWorld()),
      ),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存小红书笔记',
        title: XHSF.XHS_UNTITLED_TITLE_FALLBACK,
        author: 'Alice',
        publishedAt: '2024-09-06',
        sourceUrl: cleanXhsUrl(sanitizedXhsPageUrl(XHSF.XHS_UNTITLED_URL)),
        bodyTokens: [XHSF.XHS_UNTITLED_CLEAN_DESC, '#无题'],
        excluded: ['评论区噪音', '推荐流噪音', '登录弹窗噪音', '侧边导航噪音', 'comment-noise'],
        markdownImages: ['untitled-one.jpg'],
        snapshotImages: ['untitled-one.jpg'],
        imageCount: 1,
      },
    },
    {
      id: 'xhs-video-dom-fallback',
      catalogId: 'xhs-video-dom-fallback',
      platform: 'xiaohongshu',
      title: '小红书视频（DOM 降级）',
      expectedLabel: '保存小红书笔记',
      pageUrl: sanitizedXhsPageUrl(XHSF.XHS_VIDEO_URL),
      html: rewriteXhsString(XHSF.buildXhsVideoPage()),
      expect: {
        outcome: 'saved',
        cardTitle: '已保存小红书笔记',
        title: XHSF.XHS_VIDEO_TITLE,
        author: 'Alice',
        publishedAt: '2024-09-07',
        sourceUrl: cleanXhsUrl(sanitizedXhsPageUrl(XHSF.XHS_VIDEO_URL)),
        bodyTokens: [XHSF.XHS_VIDEO_DESC, '#视频'],
        excluded: ['评论区噪音', '推荐流噪音', '登录弹窗噪音', '侧边导航噪音', 'blob:', XHSF.XHS_VIDEO_BLOB],
        video: { poster: 'video-dom-poster.jpg', ffId: 'v1' },
        markdownImages: [],
        savedImages: ['video-dom-poster.jpg'],
        snapshotImages: ['video-dom-poster.jpg'],
        imageCount: 1,
      },
    },
    {
      id: 'common-partial-success',
      catalogId: 'common-partial-success',
      platform: 'xiaohongshu',
      title: '小红书部分图片失败反馈',
      expectedLabel: '保存小红书笔记',
      pageUrl: partial.pageUrl,
      html: partial.html,
      expect: {
        outcome: 'saved',
        cardTitle: '已保存小红书笔记',
        title: PARTIAL_TITLE,
        author: 'Alice',
        publishedAt: '2024-09-06',
        sourceUrl: cleanXhsUrl(partial.pageUrl),
        bodyTokens: [PARTIAL_DESC_CLEAN, '#样例'],
        excluded: ['评论区噪音', '推荐流噪音', '登录弹窗噪音', 'side-bar'],
        markdownImages: ['order-one.jpg', 'order-two-dft.jpg', 'order-three.jpg', PARTIAL_MISSING_URL],
        snapshotImages: [
          'order-one.jpg',
          'order-two-dft.jpg',
          'order-three.jpg',
          PARTIAL_MISSING_URL,
        ],
        imageCount: 4,
        partialFailure: {
          savedCount: 3,
          failedCount: 1,
          failedUrl: PARTIAL_MISSING_URL,
          cardDetailIncludes: ['新增 1', '图片 3', '图片失败 1', '已写入 Fullfold。'],
        },
      },
    },
    {
      id: 'xhs-login-restricted',
      catalogId: 'xhs-login-restricted',
      platform: 'xiaohongshu',
      title: '小红书登录受限',
      expectedLabel: '保存小红书笔记',
      pageUrl: sanitizedXhsPageUrl(XHSF.XHS_LOGIN_URL),
      html: injectMainWorld(
        rewriteXhsString(XHSF.buildXhsLoginWallPage()),
        rewriteXhsDeep(XHSF.buildXhsStaleMainWorld()),
      ),
      expect: {
        outcome: 'failed',
        cardTitle: '没能提取这篇文章',
        cardDetail: XHSF.XHS_LOGIN_ERROR,
        excludedStale: [XHSF.XHS_STALE_TITLE, XHSF.XHS_STALE_IMAGE],
      },
    },
  ];
}

/* ------------------------------------------------------------------ */
/* 本地样本/合成图服务（仅 127.0.0.1:5177）                             */
/* ------------------------------------------------------------------ */

function createSampleHandler(pagesByPath) {
  return (req, res) => {
    try {
      const url = new URL(req.url ?? '/', `http://127.0.0.1:${SAMPLE_PORT}`);
      const pathname = url.pathname;
      if (req.method === 'HEAD') {
        res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
        res.end();
        return;
      }
      if (pagesByPath.has(pathname)) {
        res.writeHead(200, {
          'content-type': 'text/html; charset=utf-8',
          'cache-control': 'no-store',
        });
        res.end(pagesByPath.get(pathname));
        return;
      }
      if (pathname.startsWith('/img/xhs/')) {
        const raw = decodeURIComponent(pathname.slice('/img/xhs/'.length));
        const canonical = raw.split(/[!?]/)[0];
        if (canonical.includes('missing-')) {
          res.writeHead(404, { 'content-type': 'text/plain; charset=utf-8' });
          res.end('missing synthetic image');
          return;
        }
        const info = xhsImageInfo(canonical);
        res.writeHead(200, {
          'content-type': 'image/png',
          'content-length': String(info.png.length),
          'cache-control': 'no-store',
        });
        res.end(info.png);
        return;
      }
      if (pathname.startsWith('/media/')) {
        const canonical = decodeURIComponent(pathname.slice('/media/'.length));
        const info = xImageInfo(canonical);
        res.writeHead(200, {
          'content-type': 'image/png',
          'content-length': String(info.png.length),
          'cache-control': 'no-store',
        });
        res.end(info.png);
        return;
      }
      if (pathname === '/favicon.ico') {
        const info = imageInfo('favicon');
        res.writeHead(200, { 'content-type': 'image/png', 'content-length': String(info.png.length) });
        res.end(info.png);
        return;
      }
      if (pathname.startsWith('/profile_images/') || pathname.startsWith('/emoji/')) {
        const info = imageInfo(`x:decor:${pathname}`);
        res.writeHead(200, { 'content-type': 'image/png', 'content-length': String(info.png.length) });
        res.end(info.png);
        return;
      }
      res.writeHead(404, { 'content-type': 'text/plain; charset=utf-8' });
      res.end('not found');
    } catch (error) {
      res.writeHead(500, { 'content-type': 'text/plain; charset=utf-8' });
      res.end(String(error));
    }
  };
}

/* ------------------------------------------------------------------ */
/* 隔离桥 + Chrome 沙箱 + CDP                                           */
/* ------------------------------------------------------------------ */

const state = {
  tmpRoot: null,
  home: null,
  libraryRoot: null,
  harness: null,
  hello: null,
  harnessStderr: '',
  proxyServer: null,
  proxySockets: new Set(),
  sampleServer: null,
  chromeProc: null,
  chromeStderr: '',
  ws: null,
  cdp: null,
  evalIn: null,
  waitFor: null,
  attachTarget: null,
  summary: null,
  rawSecrets: [],
  exitCode: 0,
};

async function startHarness(harnessProfilePath) {
  state.harnessStderr = '';
  const child = spawn('sandbox-exec', ['-f', harnessProfilePath, HARNESS], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: {
      ...process.env,
      HOME: state.home,
      APPDATA: state.home,
      LOCALAPPDATA: state.home,
      XDG_CONFIG_HOME: state.home,
      FULLFOLD_BRIDGE_LIB: state.libraryRoot,
      FULLFOLD_BRIDGE_CODE: CODE,
      FULLFOLD_BRIDGE_EDITION: 'dev',
    },
  });
  state.harness = child;
  child.stderr.on('data', (chunk) => {
    state.harnessStderr += chunk.toString('utf8');
  });
  const lines = [];
  let buffer = '';
  let waiter = null;
  child.stdout.on('data', (chunk) => {
    buffer += chunk.toString('utf8');
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (!line) continue;
      if (waiter) {
        const resolve = waiter;
        waiter = null;
        resolve(line);
      } else {
        lines.push(line);
      }
    }
  });
  const nextLine = (timeoutMs = 5000) =>
    new Promise((resolve, reject) => {
      if (lines.length > 0) {
        resolve(lines.shift());
        return;
      }
      const timer = setTimeout(() => {
        if (waiter === onLine) waiter = null;
        reject(new Error(`harness line timeout; stderr=${state.harnessStderr.slice(-500)}`));
      }, timeoutMs);
      function onLine(line) {
        clearTimeout(timer);
        resolve(line);
      }
      waiter = onLine;
    });
  state.hello = JSON.parse(await nextLine(10000));
  log('bridge harness hello', JSON.stringify(state.hello));
  return { nextLine };
}

async function approvePending(nextLine) {
  for (let attempt = 1; attempt <= 50; attempt += 1) {
    state.harness.stdin.write('approve\n');
    let event;
    try {
      event = JSON.parse(await nextLine(2500));
    } catch (error) {
      log('approve read retry', attempt, String(error));
      await sleep(150);
      continue;
    }
    log('harness approve response', JSON.stringify(event));
    if (event && event.ok === true) return true;
    await sleep(150);
  }
  throw new Error('harness approve never succeeded');
}

async function pickFreeDevPort() {
  const preferred = Number(process.env.FULLFOLD_REAL_ENTRY_DEV_PORT || 47810);
  const candidates = [...new Set([preferred, ...Array.from({ length: 10 }, (_, i) => 47810 + i)])].filter(
    (port) => Number.isInteger(port) && port >= 47810 && port <= 47819,
  );
  for (const port of candidates) {
    const available = await new Promise((resolve) => {
      const probe = net.createServer();
      probe.once('error', () => resolve(false));
      probe.listen(port, '127.0.0.1', () => probe.close(() => resolve(true)));
    });
    if (available) return port;
  }
  throw new Error('开发版隔离端口 47810–47819 均被占用');
}

async function startProxy() {
  const server = net.createServer((client) => {
    const upstream = net.connect({ host: '127.0.0.1', port: state.hello.port });
    state.proxySockets.add(client);
    state.proxySockets.add(upstream);
    const cleanup = () => {
      state.proxySockets.delete(client);
      state.proxySockets.delete(upstream);
    };
    client.on('close', cleanup);
    upstream.on('close', cleanup);
    client.on('error', () => upstream.destroy());
    upstream.on('error', () => client.destroy());
    client.pipe(upstream);
    upstream.pipe(client);
  });
  state.proxyServer = server;
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(DEV_PORT, '127.0.0.1', resolve);
  });
  log(`port forwarder listening 127.0.0.1:${DEV_PORT} -> synthetic bridge ${state.hello.port}`);
  assert.notEqual(state.hello.port, 47800, '隔离桥不应占用默认端口 47800');
}

async function stopProxy() {
  if (!state.proxyServer) return;
  const server = state.proxyServer;
  state.proxyServer = null;
  for (const socket of state.proxySockets) {
    try {
      socket.destroy();
    } catch {
      // ignore
    }
  }
  state.proxySockets.clear();
  server.closeAllConnections?.();
  await Promise.race([new Promise((resolve) => server.close(() => resolve())), sleep(1000)]);
}

function readHelloLine(child, stderrRef) {
  return new Promise((resolve, reject) => {
    let buffer = '';
    const cleanup = () => {
      child.stdout.off('data', onData);
      child.off('exit', onExit);
    };
    const onData = (chunk) => {
      buffer += chunk.toString('utf8');
      const newline = buffer.indexOf('\n');
      if (newline < 0) return;
      cleanup();
      resolve(buffer.slice(0, newline).trim());
    };
    const onExit = (code) => {
      cleanup();
      reject(new Error(`bridge harness exited early code=${code}: ${stderrRef()}`));
    };
    child.stdout.on('data', onData);
    child.once('exit', onExit);
  });
}

async function startInfrastructure(pagesByPath) {
  if (!existsSync(EXT)) throw new Error(`找不到 extension/dist：${EXT}（先运行 cd extension && npm run build）`);
  if (!existsSync(HARNESS)) {
    throw new Error(
      `找不到 bridge_harness：${HARNESS}（先运行 cargo build --example bridge_harness --manifest-path crates/bridge/Cargo.toml --locked）`,
    );
  }
  if (!existsSync(CHROME)) throw new Error(`找不到 Chrome：${CHROME}`);
  await rm(EVIDENCE, { recursive: true, force: true });
  await mkdir(EVIDENCE, { recursive: true });
  state.tmpRoot = await mkdtemp(path.join(os.tmpdir(), 'ff-capture-quality-real-entry-'));
  state.home = path.join(state.tmpRoot, 'home');
  state.libraryRoot = path.join(state.tmpRoot, 'library');
  await mkdir(state.home, { recursive: true });

  const harnessProfilePath = path.join(state.tmpRoot, 'harness.sb');
  await writeFile(
    harnessProfilePath,
    `(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:${SAMPLE_PORT}"))
`,
  );
  const bridgeIO = await startHarness(harnessProfilePath);
  await startProxy();

  const handler = createSampleHandler(pagesByPath);
  state.sampleServer = http.createServer(handler);
  await new Promise((resolve, reject) => {
    state.sampleServer.once('error', reject);
    state.sampleServer.listen(SAMPLE_PORT, '127.0.0.1', () => {
      log(`sample server listening on 127.0.0.1:${SAMPLE_PORT}`);
      resolve();
    });
  });

  const chromeProfilePath = path.join(state.tmpRoot, 'chrome.sb');
  await writeFile(
    chromeProfilePath,
    `(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:${DEV_PORT}"))
(allow network-outbound (remote ip "localhost:${SAMPLE_PORT}"))
`,
  );
  const hostRules = [
    'MAP x.com 127.0.0.1',
    'MAP pbs.twimg.com 127.0.0.1',
    'MAP abs.twimg.com 127.0.0.1',
    'MAP www.xiaohongshu.com 127.0.0.1',
  ].join(', ');
  const profileDir = path.join(state.tmpRoot, 'chrome-profile');
  const chromeProc = spawn(
    'sandbox-exec',
    [
      '-f',
      chromeProfilePath,
      CHROME,
      '--headless=new',
      '--no-sandbox',
      '--disable-setuid-sandbox',
      '--remote-debugging-port=0',
      `--user-data-dir=${profileDir}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--disable-background-networking',
      '--disable-sync',
      '--disable-default-apps',
      '--no-proxy-server',
      `--host-resolver-rules=${hostRules}`,
      '--window-size=360,700',
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] },
  );
  state.chromeProc = chromeProc;
  chromeProc.stderr.on('data', (chunk) => {
    state.chromeStderr += chunk.toString('utf8');
  });
  log(`chrome pid=${chromeProc.pid} under sandbox allowlist (47810,${SAMPLE_PORT} only)`);
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`chrome devtools timeout: ${state.chromeStderr.slice(-800)}`)),
      15000,
    );
    chromeProc.stderr.on('data', () => {
      const match = /DevTools listening on (ws:\/\/\S+)/.exec(state.chromeStderr);
      if (match) {
        clearTimeout(timer);
        resolve(match[1]);
      }
    });
    chromeProc.once('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`chrome exited early code=${code}: ${state.chromeStderr.slice(-800)}`));
    });
  });

  const ws = new WebSocket(wsUrl);
  state.ws = ws;
  await new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve);
    ws.addEventListener('error', reject);
  });
  let nextId = 1;
  const pending = new Map();
  ws.addEventListener('message', (event) => {
    const msg = JSON.parse(String(event.data));
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) reject(new Error(JSON.stringify(msg.error)));
      else resolve(msg.result);
    }
  });
  state.cdp = (method, params = {}, sessionId) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`CDP timeout ${method}`));
        }
      }, 30000);
      pending.set(id, {
        resolve: (value) => {
          clearTimeout(timer);
          resolve(value);
        },
        reject: (error) => {
          clearTimeout(timer);
          reject(error);
        },
      });
      ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    });
  };
  state.evalIn = async (sessionId, expression, awaitPromise = true) => {
    const res = await state.cdp(
      'Runtime.evaluate',
      { expression, awaitPromise, returnByValue: true, userGesture: true },
      sessionId,
    );
    if (res.exceptionDetails) {
      throw new Error(`evaluate failed: ${JSON.stringify(res.exceptionDetails).slice(0, 1200)}`);
    }
    return res.result?.value;
  };
  state.waitFor = async (fn, label, timeoutMs = 20000, interval = 100) => {
    const deadline = Date.now() + timeoutMs;
    let last;
    while (Date.now() < deadline) {
      try {
        last = await fn();
        if (last) return last;
      } catch (error) {
        last = String(error);
      }
      await sleep(interval);
    }
    throw new Error(`waitFor timeout (${label}): last=${JSON.stringify(last)}`);
  };
  state.attachTarget = async (targetId) => {
    const att = await state.cdp('Target.attachToTarget', { targetId, flatten: true });
    await state.cdp('Runtime.enable', {}, att.sessionId);
    await state.cdp('Page.enable', {}, att.sessionId);
    return att.sessionId;
  };
  return { bridgeIO, hostRules, harnessProfilePath, chromeProfilePath };
}

const extensionId = { value: null };
async function loadExtension() {
  const { id } = await state.cdp('Extensions.loadUnpacked', { path: EXT });
  extensionId.value = id;
  log('loaded extension', id);
  const installed = await state.cdp('Extensions.getExtensions');
  assert.ok(installed.extensions.some((entry) => entry.id === id), '扩展未出现在已加载清单');
  await state.waitFor(
    async () =>
      (await state.cdp('Target.getTargets')).targetInfos.some(
        (target) =>
          target.type === 'service_worker' &&
          target.url === `chrome-extension://${id}/background.js`,
      ),
    'extension service worker',
    10000,
  );
  return { id, installed };
}

async function popupState(sid) {
  return JSON.parse(
    await state.evalIn(
      sid,
      `(() => {
        const text = (id) => document.getElementById(id)?.textContent?.trim() ?? null;
        const visible = (id) => {
          const el = document.getElementById(id);
          return Boolean(el && !el.classList.contains('hidden') && getComputedStyle(el).display !== 'none');
        };
        return JSON.stringify({
          href: location.href,
          title: document.title,
          conn: document.getElementById('recheck-btn')?.dataset.conn ?? null,
          connText: text('bridge-badge-text'),
          saveLabel: text('save-article-label'),
          saveDisabled: Boolean(document.getElementById('save-article-btn')?.disabled),
          pairVisible: visible('pair-panel'),
          pairTitle: text('pair-title'),
          folderOptions: Array.from(document.querySelectorAll('#folder-select option')).map((option) => ({
            value: option.value,
            text: option.textContent,
          })),
          alerts: Array.from(document.querySelectorAll('.alert-card')).map((card) => ({
            className: card.className,
            title: card.querySelector('.alert-title')?.textContent ?? '',
            desc: card.querySelector('.alert-desc')?.textContent ?? '',
            actions: Array.from(card.querySelectorAll('.mini-btn')).map((button) => button.textContent ?? ''),
          })),
          bodyText: (document.body.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 600),
        });
      })()`,
    ),
  );
}

async function sanitizedStorage(sid) {
  // 实际凭证只留在内存做泄漏审计，绝不写入日志或证据；证据里连凭证键名也不保留。
  const secrets = await state.evalIn(
    sid,
    `chrome.storage.local.get(null).then((all) => Object.entries(all)
      .filter(([key, value]) => /bridgeToken/i.test(key) && typeof value === 'string' && value)
      .map(([, value]) => value))`,
  );
  for (const secret of secrets ?? []) {
    if (secret && !state.rawSecrets.includes(secret)) state.rawSecrets.push(secret);
  }
  return state.evalIn(
    sid,
    `chrome.storage.local.get(null).then((all) => {
      const out = {};
      let redactedCredentials = 0;
      for (const [key, value] of Object.entries(all)) {
        if (/bridgeToken/i.test(key)) {
          if (value) redactedCredentials += 1;
          continue;
        }
        if (key === 'Fullfold.offlineQueue' && Array.isArray(value)) out[key] = value.map((item) => ({
          id: item.id, label: item.label, payloadKind: item.payload?.kind ?? null,
          payloadTitle: item.payload?.title ?? item.payload?.article?.title ?? item.payload?.source?.title ?? null,
          payloadSourceUrl: item.payload?.source?.url ?? null,
          payloadImages: Array.isArray(item.payload?.images) ? item.payload.images.length : 0,
          retryCount: item.retryCount ?? 0, lastError: item.lastError ?? null,
        }));
        else if (key === 'Fullfold.offlineFailures' && Array.isArray(value)) out[key] = value.length;
        else if (key === 'Fullfold.lastResult') out[key] = value ? { kind: value.kind, ok: value.ok, message: value.message } : null;
        else out[key] = value;
      }
      if (redactedCredentials > 0) out['<redacted-bridge-credential>'] = '<present>';
      return out;
    })`,
  );
}

async function openSamplePage(sampleSid, scenario) {
  await state.cdp('Page.navigate', { url: scenario.pageUrl }, sampleSid);
  await state.waitFor(
    async () =>
      (await state.evalIn(sampleSid, 'location.href')) === scenario.pageUrl &&
      (await state.evalIn(sampleSid, 'document.readyState')) === 'complete',
    `sample page loaded ${scenario.id}`,
    15000,
  );
}

async function openPopup() {
  const target = await state.cdp('Target.createTarget', {
    url: `chrome-extension://${extensionId.value}/popup.html`,
    background: true,
  });
  const sid = await state.attachTarget(target.targetId);
  await state.cdp(
    'Emulation.setDeviceMetricsOverride',
    { width: 345, height: 600, deviceScaleFactor: 2, mobile: false },
    sid,
  );
  return { targetId: target.targetId, sid };
}

async function fillOptions(sid, folderId, tag) {
  await state.evalIn(
    sid,
    `(() => {
      const select = document.getElementById('folder-select');
      select.value = ${JSON.stringify(folderId)};
      select.dispatchEvent(new Event('change', { bubbles: true }));
      const input = document.getElementById('tags-input');
      input.value = ${JSON.stringify(tag)};
      input.dispatchEvent(new Event('input', { bubbles: true }));
      return { folder: select.value, tags: input.value };
    })()`,
  );
}

/* ------------------------------------------------------------------ */
/* 读取隔离图库落盘证据                                                 */
/* ------------------------------------------------------------------ */

async function findItems(root) {
  const out = [];
  async function walk(dir, depth = 0) {
    if (depth > 5) return;
    let entries;
    try {
      entries = await readdir(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) await walk(full, depth + 1);
      else if (entry.name === 'item.json') {
        try {
          const item = JSON.parse(await readFile(full, 'utf8'));
          out.push({ dir: path.dirname(full), item });
        } catch {
          // ignore partial atomic write
        }
      }
    }
  }
  await walk(root);
  return out;
}

async function loadStoredItem(entry) {
  const contentPath = path.join(entry.dir, 'files/content.md');
  const snapshotPath = path.join(entry.dir, 'files/snapshot.html');
  const itemJsonPath = path.join(entry.dir, 'item.json');
  const itemJsonBytesRaw = await readFile(itemJsonPath);
  const contentMd = existsSync(contentPath) ? await readFile(contentPath, 'utf8') : null;
  let snapshotHtml = null;
  let snapshotBytes = 0;
  let snapshotSha256 = null;
  if (existsSync(snapshotPath)) {
    const bytes = await readFile(snapshotPath);
    snapshotHtml = bytes.toString('utf8');
    snapshotBytes = bytes.length;
    snapshotSha256 = sha256(bytes);
  }
  const fileList = [];
  async function walkFiles(dir, prefix = '') {
    for (const dirent of await readdir(dir, { withFileTypes: true })) {
      const full = path.join(dir, dirent.name);
      const rel = prefix ? `${prefix}/${dirent.name}` : dirent.name;
      if (dirent.isDirectory()) await walkFiles(full, rel);
      else {
        const info = await stat(full);
        const bytes = await readFile(full);
        fileList.push({ path: rel, bytes: info.size, sha256: sha256(bytes) });
      }
    }
  }
  await walkFiles(entry.dir);
  fileList.sort((a, b) => a.path.localeCompare(b.path));
  return {
    relativeDir: path.relative(state.hello.root, entry.dir).split(path.sep).join('/'),
    dir: entry.dir,
    item: entry.item,
    itemJsonRaw: itemJsonBytesRaw.toString('utf8'),
    itemJsonBytes: itemJsonBytesRaw.length,
    itemJsonSha256: sha256(itemJsonBytesRaw),
    contentMd,
    snapshotHtml,
    snapshotBytes,
    snapshotSha256,
    files: fileList,
  };
}

/* ------------------------------------------------------------------ */
/* 逐场景校验（可执行期望）                                             */
/* ------------------------------------------------------------------ */

function markdownImageDests(markdown) {
  return Array.from(markdown.matchAll(/!\[[^\]]*\]\(([^)]+)\)/g), (match) => match[1] ?? '');
}

function htmlImageSources(html) {
  return Array.from(html.matchAll(/<img\b[^>]*\bsrc\s*=\s*["']([^"']*)["']/gi), (match) => match[1] ?? '');
}

function assertOrder(text, tokens, label) {
  let last = -1;
  for (const token of tokens) {
    const index = text.indexOf(token);
    assert.ok(index >= 0, `${label} 缺少片段：${token}`);
    assert.ok(index > last, `${label} 片段顺序不对：${token}`);
    last = index;
  }
}

function expectedRel(scenario, imageName) {
  if (imageName.startsWith('http://') || imageName.startsWith('https://')) return imageName;
  return scenario.platform === 'x' ? xImageInfo(imageName).rel : xhsImageInfo(imageName).rel;
}

/** core sanitize 后 snapshot.html 位于 files/ 目录下，本地图片引用相对为 inline/<sha>.png。 */
function expectedSnapshotRel(scenario, imageName) {
  const rel = expectedRel(scenario, imageName);
  return rel.startsWith('files/') ? rel.slice('files/'.length) : rel;
}

const SYNTHETIC_AUTHORS = new Set(['Alice (@alice)', 'Alice']);
const SYNTHETIC_HANDLES = new Set(['@alice', '@bob']);
const SYNTHETIC_URL_HOSTS = new Set([
  'x.com',
  'www.xiaohongshu.com',
  'pbs.twimg.com',
  'abs.twimg.com',
  '127.0.0.1',
]);

function auditSyntheticItemJson(scenario, stored) {
  const raw = stored.itemJsonRaw;
  const findings = [];
  const credentialPatterns = [
    ['token-word', /token/i],
    ['bridge-credential-key', /bridgeToken/i],
    ['bearer', /Bearer\s+[A-Za-z0-9._-]+/i],
    ['authorization-header', /Authorization\s*[:=]/i],
    ['cookie', /(?:Set-)?Cookie\s*[:=]/i],
    ['pairing-code', new RegExp(`\\b${CODE}\\b`)],
  ];
  for (const [name, re] of credentialPatterns) {
    if (re.test(raw)) findings.push(`credential:${name}`);
  }
  if (state.rawSecrets.some((secret) => secret && raw.includes(secret))) {
    findings.push('credential:raw-bridge-token');
  }
  const privatePathPatterns = [
    ['user-home', /\/Users\//],
    ['home', /\/home\//],
    ['var-folders', /\/var\/folders\//],
    ['private-tmp', /\/private\//],
    ['windows-drive', /[A-Za-z]:\\\\/],
    ['file-url', /file:\/\//i],
  ];
  for (const [name, re] of privatePathPatterns) {
    if (re.test(raw)) findings.push(`private-path:${name}`);
  }
  const localUserFinding = privacyIdentifierFinding(raw, LOCAL_USER_IDENTIFIERS);
  if (localUserFinding) findings.push(localUserFinding);
  if (state.tmpRoot && raw.includes(state.tmpRoot)) findings.push('private-path:temp-root');
  if (raw.includes(REPO_ROOT)) findings.push('private-path:worktree-root');
  if (os.homedir() && raw.includes(os.homedir())) findings.push('private-path:home-dir');

  if (!SYNTHETIC_AUTHORS.has(stored.item.author)) findings.push('account:unexpected-author');
  if (/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/.test(raw)) findings.push('account:email');
  const handles = raw.match(/@[A-Za-z0-9_]+/g) ?? [];
  for (const handle of handles) {
    if (!SYNTHETIC_HANDLES.has(handle)) findings.push(`account:unexpected-handle:${handle}`);
  }
  const urls = raw.match(/https?:\/\/[^\s"\\]+/g) ?? [];
  for (const value of urls) {
    try {
      const parsed = new URL(value);
      if (!SYNTHETIC_URL_HOSTS.has(parsed.hostname)) {
        findings.push(`account:unexpected-url-host:${parsed.hostname}`);
      }
      if (parsed.port !== String(SAMPLE_PORT)) findings.push('account:non-local-url');
    } catch {
      findings.push('account:unparseable-url');
    }
  }
  const joined = findings.join(',');
  return {
    passed: findings.length === 0,
    scenarioId: scenario.id,
    bytes: stored.itemJsonBytes,
    sha256: stored.itemJsonSha256,
    rawBridgeSecretsChecked: state.rawSecrets.length,
    checks: {
      noTokenOrCredential: !/(credential|token|bearer|authorization|cookie|pairing)/.test(joined),
      noRealAccount: !/(account|email|handle)/.test(joined),
      noPrivatePath: !/private-path/.test(joined),
    },
    findings,
  };
}

function verifyStoredScenario(scenario, stored, popup, storage) {
  const { expect } = scenario;
  const { item, contentMd, snapshotHtml } = stored;
  const checks = {};

  assert.ok(contentMd, '缺少 files/content.md');
  assert.ok(snapshotHtml, '缺少 files/snapshot.html');
  assert.ok(item.kind === 'article', `条目 kind 应为 article，实际 ${item.kind}`);
  assert.equal(item.title, expect.title, 'item.title');
  assert.equal(item.author, expect.author, 'item.author');
  assert.equal(item.published_at, expect.publishedAt, 'item.published_at');
  assert.equal(item.source_url, expect.sourceUrl, 'item.source_url');
  assert.ok(item.tags.includes(scenario.id), 'item.tags 应包含场景标签');
  assert.ok(item.folders.includes(state.hello.folder_id), 'item.folders 应包含隔离测试文件夹');

  for (const token of expect.bodyTokens) {
    assert.ok(contentMd.includes(token), `content.md 缺少正文/结构片段：${token}`);
  }
  let copyGap = null;
  for (const token of expect.excluded) {
    assert.ok(!contentMd.includes(token), `content.md 不应包含噪音/越界片段：${token}`);
    if (scenario.id === 'x-article-longform' && token === 'Copy') {
      // 已有产品欠账：content.md 已剔除 Copy，但核心落盘快照仍保留代码块 role=button 的 Copy 文本。
      // 不把它当完全去噪通过，独立记为可重复失败场景，供已排生产提取批次修复后转绿。
      const copyPresent = snapshotHtml.includes('Copy');
      const markerMatch = snapshotHtml.match(
        /<span[^>]*role=["']button["'][^>]*>\s*Copy\s*<\/span>/i,
      );
      copyGap = {
        id: 'x-article-snapshot-copy-button',
        status: copyPresent ? 'failed' : 'passed',
        expected: 'snapshot.html 代码块不应保留 role=button 的 Copy 按钮文本',
        observed: {
          copyTextPresent: copyPresent,
          marker: markerMatch?.[0] ?? null,
        },
        contentMdExcludesCopy: true,
        productGap: true,
        reproducibleOfflineCommand:
          'cd extension && ./node_modules/.bin/vitest run test/capture-quality/x.quality.test.ts -t "已知产品缺口"',
        reproducibleOfflineTest:
          'x.quality.test.ts > 已知产品缺口：长文章快照 Copy 噪音 > [已知产品缺口] 快照不应保留代码块内 role=button 的 Copy 按钮文本',
        note: 'content.md 已剔除 Copy；快照仍保留，独立记为已知产品缺口失败场景，不计作完全去噪通过。',
      };
      continue;
    }
    assert.ok(!snapshotHtml.includes(token), `snapshot.html 不应包含噪音/越界片段：${token}`);
  }
  assert.ok(snapshotHtml.includes('data-fullfold-snapshot-shell="1"'), '快照缺少统一外壳标记');

  const expectedImageRels = expect.markdownImages.map((name) => expectedRel(scenario, name));
  const markdownDests = markdownImageDests(contentMd);
  assert.deepEqual(markdownDests, expectedImageRels, 'content.md 图片目标顺序');

  const expectedSnapshotRels = expect.snapshotImages.map((name) =>
    expectedSnapshotRel(scenario, name),
  );
  const snapshotSrcs = htmlImageSources(snapshotHtml);
  assert.deepEqual(snapshotSrcs, expectedSnapshotRels, 'snapshot.html 图片顺序');

  if (expect.video) {
    const videoPosterPath = `files/videos/${expect.video.ffId}.png`;
    const videoFile = stored.files.find((file) => file.path === videoPosterPath);
    assert.ok(videoFile, `缺少视频封面文件：${videoPosterPath}`);
    assert.equal(
      videoFile.sha256,
      xhsImageInfo(expect.video.poster).sha256,
      '视频封面落盘字节应与合成 PNG 一致',
    );
    assert.ok(
      contentMd.includes(
        `<video data-ff-id="${expect.video.ffId}" poster="${videoPosterPath}"></video>`,
      ),
      'content.md 应原位输出本地化 poster 的 <video data-ff-id> 标签',
    );
    assert.ok(snapshotHtml.includes('data-fullfold-video="1"'), '视频快照缺少封面卡标记');
    assert.ok(!snapshotHtml.includes('<video'), '视频快照不应保留 <video>');
    assert.ok(markdownDests.length === 0, '视频笔记不应把封面伪装成普通图片 Markdown');
  }

  const expectedSavedImages = expect.savedImages ?? expect.markdownImages;
  const expectedSavedRels = expectedSavedImages.map((name) => expectedRel(scenario, name));
  const successfulRels = expect.partialFailure
    ? expectedSavedRels.slice(0, expect.partialFailure.savedCount)
    : expectedSavedRels;
  assert.equal(stored.files.filter((file) => file.path.startsWith('files/inline/')).length, successfulRels.length, '落盘图片文件数');
  for (const rel of successfulRels) {
    const file = stored.files.find((entry) => entry.path === rel);
    assert.ok(file, `缺少落盘图片文件：${rel}`);
    const keyName = expectedSavedImages.find((name) => expectedRel(scenario, name) === rel);
    const info =
      scenario.platform === 'x' ? xImageInfo(keyName) : xhsImageInfo(keyName);
    assert.equal(file.sha256, info.sha256, `落盘图片字节应与合成 PNG 一致：${rel}`);
  }
  assert.equal(item.cover, successfulRels[0], 'item.cover 应指向首图本地文件');
  assert.deepEqual(
    (item.inline_images ?? []).map((entry) => entry.path),
    successfulRels,
    'item.inline_images 顺序',
  );

  if (expect.partialFailure) {
    const partial = expect.partialFailure;
    assert.equal(item.failed_images.length, partial.failedCount, 'item.failed_images 数量');
    assert.ok(
      item.failed_images.some((url) => url === partial.failedUrl),
      'item.failed_images 应记录失败图片 URL',
    );
    const card = popup.alerts.find(
      (entry) => entry.className.includes('ok') && entry.title === expect.cardTitle,
    );
    assert.ok(card, '弹窗应显示保存成功（部分成功）卡片');
    for (const snippet of partial.cardDetailIncludes) {
      assert.ok(card.desc.includes(snippet), `弹窗部分失败反馈缺少：${snippet}`);
    }
    checks.partialFailure = {
      failedImages: item.failed_images,
      cardTitle: card.title,
      cardDesc: card.desc,
    };
  } else {
    assert.deepEqual(item.failed_images, [], '成功场景不应有 failed_images');
  }

  const card = popup.alerts.find(
    (entry) => entry.className.includes('ok') && entry.title === expect.cardTitle,
  );
  assert.ok(card, `弹窗应显示成功卡片 ${expect.cardTitle}`);
  assert.ok(card.desc.includes('已写入 Fullfold'), '成功卡片应确认已写入 Fullfold');
  assert.ok(card.desc.includes('新增 1'), '成功卡片应包含新增 1');
  if (!expect.partialFailure) {
    assert.ok(
      card.desc.includes(`图片 ${expect.imageCount}`),
      `成功卡片应包含图片 ${expect.imageCount}，实际：${card.desc}`,
    );
    assert.ok(!card.desc.includes('图片失败'), '成功卡片不应误报图片失败');
  }
  assert.ok(storage['Fullfold.lastResult']?.ok === true, '扩展 lastResult 应为成功');
  const liveAlertsSanitized = JSON.stringify(popup);
  for (const stale of ['bridgeToken"', 'Bearer ']) {
    assert.ok(!liveAlertsSanitized.includes(stale), '弹窗证据不应包含令牌');
  }

  checks.title = item.title;
  checks.author = item.author;
  checks.publishedAt = item.published_at;
  checks.sourceUrl = item.source_url;
  checks.cover = item.cover;
  checks.inlineImages = item.inline_images;
  checks.failedImages = item.failed_images;
  checks.markdownImageOrder = markdownDests;
  checks.snapshotImageOrder = snapshotSrcs;
  checks.snapshotBytes = stored.snapshotBytes;
  checks.snapshotSha256 = stored.snapshotSha256;
  checks.itemJsonBytes = stored.itemJsonBytes;
  checks.itemJsonSha256 = stored.itemJsonSha256;
  checks.outputHashes = Object.fromEntries(stored.files.map((file) => [file.path, file.sha256]));
  checks.itemJsonPrivacyAudit = auditSyntheticItemJson(scenario, stored);
  assert.ok(
    checks.itemJsonPrivacyAudit.passed,
    `item.json 隐私审计失败：${checks.itemJsonPrivacyAudit.findings.join(', ')}`,
  );
  checks.files = stored.files;
  checks.popupCard = card;
  checks.snapshotChecks = snapshotSummary(scenario, snapshotHtml, item);
  if (copyGap) checks.knownGap = copyGap;
  return checks;
}

function snapshotSummary(scenario, snapshotHtml, item) {
  if (scenario.id === 'x-quote-media-attribution') {
    const { document } = new JSDOM(snapshotHtml).window;
    const bodyContainer = document.querySelector('.fullfold-snapshot__body');
    assert.ok(bodyContainer, '快照缺少 .fullfold-snapshot__body 正文容器');
    const article = bodyContainer.querySelector('article[data-testid="tweet"]');
    assert.ok(article, '快照正文容器内缺少主帖 article');
    const quote = article.querySelector('[data-testid="quoteTweet"]');
    assert.ok(quote, '主帖正文块内缺少 data-testid="quoteTweet" 引用块');
    const quoteText = quote.textContent ?? '';
    assert.ok(quoteText.includes('引用正文：两张引用图跟着引用块走。'), '引用块正文不对');
    assert.ok(!quoteText.includes('主帖正文'), '引用块不应包含主帖正文');
    assert.ok(quoteText.includes('Bob') && quoteText.includes('@bob'), '引用块应保留引用作者信息');
    const mainImages = ['MainA', 'MainB'].map((name) => expectedSnapshotRel(scenario, name));
    const quoteImages = ['QuoteA', 'QuoteB'].map((name) => expectedSnapshotRel(scenario, name));
    const mainBlockImages = Array.from(article.querySelectorAll('img'))
      .filter((img) => !img.closest('[data-testid="quoteTweet"]'))
      .map((img) => img.getAttribute('src') ?? '');
    const quoteBlockImages = Array.from(quote.querySelectorAll('img')).map(
      (img) => img.getAttribute('src') ?? '',
    );
    const quotePhotoImages = Array.from(quote.querySelectorAll('[data-testid="tweetPhoto"] img')).map(
      (img) => img.getAttribute('src') ?? '',
    );
    assert.deepEqual(mainBlockImages, mainImages, '主帖正文块图片归属');
    assert.deepEqual(quoteBlockImages, quoteImages, '引用块图片归属');
    assert.deepEqual(quotePhotoImages, quoteImages, '引用块 tweetPhoto 图片归属');
    assert.ok(
      !mainBlockImages.some((src) => quoteImages.includes(src)),
      '引用图片不应混入主帖正文块',
    );
    return {
      container: 'article[data-testid="tweet"]',
      mainBlock: { images: mainBlockImages, excludesQuoteImages: true },
      quoteBlock: {
        selector: '[data-testid="quoteTweet"]',
        images: quoteBlockImages,
        photoContainer: 'tweetPhoto',
        textOwned: true,
      },
      verifiedBlockContainment: true,
      note: '快照由真实扩展切片 + 核心库 sanitize 后落盘；DOM 校验主帖正文块与引用块各自持有对应图片。',
    };
  }
  if (scenario.id === 'x-thread-truncation') {
    assert.equal(
      (snapshotHtml.match(/data-fullfold-tweet-index="/g) ?? []).length,
      30,
      '长串快照应只有 30 个推文节',
    );
    assert.ok(snapshotHtml.includes('data-fullfold-tweet-index="30"'), '快照应包含第 30 条');
    assert.ok(!snapshotHtml.includes('data-fullfold-tweet-index="31"'), '快照不应包含第 31 条');
    return { tweetSections: 30, truncatedNotice: snapshotHtml.includes('30 条上限') };
  }
  if (scenario.id === 'x-article-longform') {
    const { document } = new JSDOM(snapshotHtml).window;
    const visibleH1 = Array.from(document.querySelectorAll('h1'));
    assert.equal(visibleH1.length, 1, '长文章快照用户可见 h1 应唯一');
    const visibleH1Text = visibleH1[0]?.textContent?.trim() ?? '';
    assert.equal(visibleH1Text, XF.X_ARTICLE_TITLE, '可见 h1 文本应与文章标题一致');
    const bodyText = document.body?.textContent ?? '';
    const bodyTitleOccurrences = bodyText.split(XF.X_ARTICLE_TITLE).length - 1;
    assert.equal(bodyTitleOccurrences, 1, '正文可见标题只应出现一次（唯一 h1），正文不重复标题');
    assert.equal(item.title, XF.X_ARTICLE_TITLE, '元数据 item.title 与可见 h1 应区分记录');
    const bodyContainer = document.querySelector('.fullfold-snapshot__body');
    const article = bodyContainer?.querySelector('[data-testid="twitterArticleReadView"]');
    assert.ok(article, '长文章正文容器内缺少 twitterArticleReadView');
    const quote = article.querySelector('[data-testid="quoteTweet"]');
    assert.ok(quote, '长文章正文块内缺少引用块');
    assert.ok((quote.textContent ?? '').includes('文内引用的观点：保留引用块。'));
    assert.ok(!(quote.textContent ?? '').includes('InnerA'));
    const quoteImages = Array.from(quote.querySelectorAll('img')).map(
      (img) => img.getAttribute('src') ?? '',
    );
    assert.deepEqual(
      quoteImages,
      [expectedSnapshotRel(scenario, 'QuotePost')],
      '长文章引用块图片归属',
    );
    const outsideQuoteImages = Array.from(article.querySelectorAll('img'))
      .filter((img) => !img.closest('[data-testid="quoteTweet"]'))
      .map((img) => img.getAttribute('src') ?? '');
    assert.deepEqual(
      outsideQuoteImages,
      ['ArticleCover', 'InnerA', 'InnerB'].map((name) => expectedSnapshotRel(scenario, name)),
      '长文章正文块（引用块之外）图片归属',
    );
    assert.ok(!snapshotHtml.includes('<script'), '长文章快照不应含 script');
    const copyMarkerMatch = snapshotHtml.match(
      /<span[^>]*role=["']button["'][^>]*>\s*Copy\s*<\/span>/i,
    );
    return {
      metadataTitle: item.title,
      visibleH1Count: visibleH1.length,
      visibleH1Text,
      bodyTitleOccurrences,
      headTitle: document.querySelector('title')?.textContent?.trim() ?? null,
      headTitleNote: '<head><title> 是元数据/标签页标题，不计入用户可见 h1',
      mainBlockImages: outsideQuoteImages,
      quoteBlock: {
        selector: '[data-testid="quoteTweet"]',
        images: quoteImages,
        textOwned: true,
      },
      copyButtonMarker: copyMarkerMatch?.[0] ?? null,
      snapshotHasCopyText: snapshotHtml.includes('Copy'),
    };
  }
  if (scenario.id === 'xhs-multi-image-order-missing') {
    const galleryMatch = snapshotHtml.match(
      /<div[^>]*class="[^"]*fullfold-xhs-gallery[^"]*"[^>]*>([\s\S]*?)<\/div>/i,
    );
    assert.ok(galleryMatch, '小红书快照应包含竖排图片列表');
    const gallerySources = htmlImageSources(galleryMatch[1]);
    const expected = ['order-one.jpg', 'order-two-dft.jpg', 'order-three.jpg', 'order-four-pre.jpg'].map(
      (name) => expectedSnapshotRel(scenario, name),
    );
    assert.deepEqual(gallerySources, expected, '小红书快照竖排图片顺序');
    return { gallerySources };
  }
  return {};
}

function verifyFailureScenario(scenario, popup, storage, itemsBefore, itemsAfter, storageText) {
  const { expect } = scenario;
  assert.equal(itemsAfter.length, itemsBefore.length, '登录受限场景不应写入任何新条目');
  const card = popup.alerts.find(
    (entry) => entry.className.includes('err') && entry.title === expect.cardTitle,
  );
  assert.ok(card, `应显示失败卡片 ${expect.cardTitle}`);
  assert.equal(card.desc, expect.cardDetail, '失败卡片应给出明确中文登录提示');
  assert.ok(!JSON.stringify(popup).includes(expect.excludedStale[0]), '弹窗不应泄露陈旧标题');
  assert.ok(!storageText.includes(expect.excludedStale[0]), '扩展存储不应泄露陈旧标题');
  // 提取阶段直接失败走 save-finish 失败卡片，不经过 announce 写 lastResult；不能要求其变成失败。
  return {
    cardTitle: card.title,
    cardDesc: card.desc,
    itemCountBefore: itemsBefore.length,
    itemCountAfter: itemsAfter.length,
    staleLeaked: false,
    lastResultUnchanged: storage['Fullfold.lastResult'] ?? null,
  };
}

function sanitizeForEvidence(value) {
  if (typeof value === 'string') {
    let out = value;
    if (state.hello?.root) out = out.split(state.hello.root).join('<isolated-temp-library>');
    if (state.tmpRoot) out = out.split(state.tmpRoot).join('<isolated-temp-root>');
    out = out.split(REPO_ROOT).join('<worktree>');
    const home = os.homedir();
    if (home) out = out.split(home).join('<home>');
    out = out.replace(new RegExp(`\\b${CODE}\\b`, 'g'), '<redacted-code>');
    return out;
  }
  if (Array.isArray(value)) return value.map((entry) => sanitizeForEvidence(entry));
  if (value && typeof value === 'object') {
    const out = {};
    for (const [key, entry] of Object.entries(value)) {
      // 原始落盘 item.json 必须逐字节保留，不能靠事后清洗掩盖内容；其隐私审计已单独执行。
      out[key] = key === 'itemJsonRaw' ? entry : sanitizeForEvidence(entry);
    }
    return out;
  }
  return value;
}

function scanEvidenceText(text) {
  const findings = [];
  if (state.rawSecrets.some((secret) => secret && text.includes(secret))) {
    findings.push('raw-bridge-token');
  }
  if (/bridgeToken/i.test(text)) findings.push('bridgeToken-key');
  if (/Bearer\s+[A-Za-z0-9._-]{8,}/i.test(text)) findings.push('bearer-value');
  if (/xsec_token|access_token|refresh_token|auth_token/i.test(text)) {
    findings.push('token-query');
  }
  if (/\btoken\b/i.test(text)) findings.push('token-word');
  if (/\/Users\//.test(text)) findings.push('user-home-path');
  if (/\/var\/folders\//.test(text)) findings.push('var-folders-path');
  if (/\/private\//.test(text)) findings.push('private-tmp-path');
  const localUserFinding = evidenceIdentifierFinding(text, LOCAL_USER_IDENTIFIERS);
  if (localUserFinding) findings.push(localUserFinding);
  if (os.homedir() && text.includes(os.homedir())) findings.push('home-dir');
  if (text.includes(REPO_ROOT)) findings.push('worktree-root');
  if (state.tmpRoot && text.includes(state.tmpRoot)) findings.push('temp-root');
  if (state.hello?.root && text.includes(state.hello.root)) findings.push('temp-library-root');
  if (new RegExp(`\\b${CODE}\\b`).test(text)) findings.push('pairing-code');
  return {
    passed: findings.length === 0,
    findings,
    rawBridgeSecretsChecked: state.rawSecrets.length,
  };
}

/* ------------------------------------------------------------------ */
/* 主流程                                                               */
/* ------------------------------------------------------------------ */

async function bootstrap() {
  const scenarios = buildScenarios();
  DEV_PORT = await pickFreeDevPort();
  const pagesByPath = new Map();
  for (const scenario of scenarios) {
    const pathname = new URL(scenario.pageUrl).pathname;
    assert.ok(!pagesByPath.has(pathname), `重复样本路由：${pathname}`);
    pagesByPath.set(pathname, scenario.html);
  }
  const infra = await startInfrastructure(pagesByPath);
  const authList = JSON.parse(readFileSync(AUTH_LIST, 'utf8'));
  const catalogIds = new Set(CAPTURE_QUALITY_SCENARIOS.map((entry) => entry.id));
  for (const scenario of scenarios) {
    assert.ok(catalogIds.has(scenario.catalogId), `场景未登记到 scenarios.ts：${scenario.catalogId}`);
  }
  const extension = await loadExtension();
  const manifestPath = path.join(EXT, 'manifest.json');
  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  const distFiles = await readdir(EXT);

  const evidence = {
    startedAt,
    environment: {
      chrome: CHROME,
      chromeMode: '--headless=new under sandbox-exec allowlist (localhost:47810, localhost:5177 only)',
      hostResolverRules: infra.hostRules,
      samplePort: SAMPLE_PORT,
      devPort: DEV_PORT,
      extensionDist: EXT,
      extensionManifestVersion: manifest.version,
      extensionVersionName: manifest.version_name ?? null,
      extensionId: extension.id,
      extensionInstalled: extension.installed,
      extensionDistEntries: distFiles.sort(),
      bridgeHarness: HARNESS,
      bridgeHarnessSha256: sha256(await readFile(HARNESS)),
      harnessHello: { ...state.hello },
      harnessSandboxed: true,
      chromeSandboxed: true,
      tempRoot: state.tmpRoot,
      evidenceDir: EVIDENCE,
    },
    realNetworkAuthorization: {
      path: path.relative(REPO_ROOT, AUTH_LIST),
      enabled: Boolean(authList.enabled),
      sampleCount: Array.isArray(authList.samples) ? authList.samples.length : 0,
      status: Array.isArray(authList.samples) && authList.samples.length === 0
        ? 'no-authorized-samples'
        : 'has-authorized-samples',
      offlineResults: Boolean(authList.offlineResults),
      note: '本脚本不读取/不访问任何实网 URL；授权清单为空时只输出最小待授权需求，不抓取未授权样本。',
    },
    plan: CAPTURE_QUALITY_SCENARIOS.map((scenario) => ({
      id: scenario.id,
      platform: scenario.platform,
      title: scenario.title,
      offlineCheck: scenario.offlineCheck,
      realWebCheck: scenario.realWebCheck,
      realEntryPlan: scenarios.some((entry) => entry.catalogId === scenario.id)
        ? 'real-extension-local-sample'
        : scenario.id === 'common-payload-contract'
          ? 'covered-across-real-entry-captures'
          : 'not-covered-by-real-entry',
    })),
    steps: {},
    scenarios: [],
    knownGaps: [],
  };

  const sampleTarget = await state.cdp('Target.createTarget', { url: 'about:blank' });
  const sampleSid = await state.attachTarget(sampleTarget.targetId);
  let paired = false;

  for (const [index, scenario] of scenarios.entries()) {
    log(`=== scenario ${index + 1}/${scenarios.length}: ${scenario.id} ===`);
    const record = {
      id: scenario.id,
      catalogId: scenario.catalogId,
      platform: scenario.platform,
      title: scenario.title,
      pageUrl: scenario.pageUrl,
      status: 'failed',
      checks: {},
      popup: null,
      storage: null,
      itemJsonRaw: null,
      itemJsonSha256: null,
      itemJsonBytes: null,
      itemJsonPrivacyAudit: null,
      error: null,
    };
    let popup = null;
    try {
      await openSamplePage(sampleSid, scenario);
      popup = await openPopup();
      if (!paired) {
        await state.waitFor(
          async () =>
            (await state.evalIn(popup.sid, `document.getElementById('recheck-btn')?.dataset.conn`)) ===
            'unpaired',
          'first popup unpaired',
          15000,
        );
        evidence.steps.unpaired = {
          state: await popupState(popup.sid),
          storage: await sanitizedStorage(popup.sid),
        };
        await state.evalIn(popup.sid, `document.getElementById('save-article-btn').click(); true`);
        await sleep(350);
        await approvePending(infra.bridgeIO.nextLine);
        await state.waitFor(
          async () =>
            (await state.evalIn(
              popup.sid,
              `document.getElementById('recheck-btn')?.dataset.conn`,
            )) === 'ready' &&
            (await state.evalIn(popup.sid, `document.querySelectorAll('#folder-select option').length`)) > 1,
          'popup ready after bridge approve',
          15000,
        );
        paired = true;
        evidence.steps.paired = {
          state: await popupState(popup.sid),
          storage: await sanitizedStorage(popup.sid),
        };
      }
      await state.waitFor(
        async () => {
          const current = await popupState(popup.sid);
          return (
            current.conn === 'ready' &&
            current.saveLabel === scenario.expectedLabel &&
            current.folderOptions.length > 1
          );
        },
        `popup ready for ${scenario.id}`,
        20000,
      );
      await fillOptions(popup.sid, state.hello.folder_id, scenario.id);
      const beforeItems = await findItems(state.hello.root);
      const beforeIds = new Set(beforeItems.map((entry) => entry.item.id));

      await state.evalIn(popup.sid, `document.getElementById('save-article-btn').click(); true`);

      if (scenario.expect.outcome === 'saved') {
        const card = await state.waitFor(
          async () => {
            const current = await popupState(popup.sid);
            return current.alerts.find(
              (entry) =>
                entry.className.includes('ok') &&
                entry.title === scenario.expect.cardTitle &&
                entry.desc.includes('已写入 Fullfold'),
            );
          },
          `saved card ${scenario.id}`,
          45000,
          120,
        );
        await state.waitFor(
          async () => (await findItems(state.hello.root)).length > beforeItems.length,
          `new item written ${scenario.id}`,
          15000,
        );
        const allItems = await findItems(state.hello.root);
        const newItems = allItems.filter((entry) => !beforeIds.has(entry.item.id));
        assert.equal(newItems.length, 1, '一次保存应只新增 1 个条目');
        const stored = await loadStoredItem(newItems[0]);
        const popupSnapshot = await popupState(popup.sid);
        const storage = await sanitizedStorage(popup.sid);
        record.popup = popupSnapshot;
        record.storage = storage;
        record.itemSummary = {
          id: stored.item.id,
          relativeDir: stored.relativeDir,
          kind: stored.item.kind,
          title: stored.item.title,
          author: stored.item.author,
          published_at: stored.item.published_at,
          source_url: stored.item.source_url,
          cover: stored.item.cover,
          inline_images: stored.item.inline_images,
          failed_images: stored.item.failed_images,
          tags: stored.item.tags,
          folders: stored.item.folders,
        };
        record.contentMd = stored.contentMd;
        record.snapshot = {
          bytes: stored.snapshotBytes,
          sha256: stored.snapshotSha256,
          html: stored.snapshotHtml,
        };
        record.files = stored.files;
        record.itemJsonRaw = stored.itemJsonRaw;
        record.itemJsonSha256 = stored.itemJsonSha256;
        record.itemJsonBytes = stored.itemJsonBytes;
        record.checks = verifyStoredScenario(
          scenario,
          stored,
          popupSnapshot,
          storage,
        );
        record.itemJsonPrivacyAudit = record.checks.itemJsonPrivacyAudit ?? null;
        assert.ok(card, '保存成功卡片应存在');
        if (record.checks.knownGap?.status === 'failed') {
          record.status = 'failed-known-gap';
          evidence.knownGaps.push({
            scenarioId: scenario.id,
            itemId: stored.item.id,
            snapshotFile: `${scenario.id}/snapshot.html`,
            ...record.checks.knownGap,
          });
          log(
            `KNOWN-GAP ${scenario.id}: ${record.checks.knownGap.id} observed=${JSON.stringify(record.checks.knownGap.observed)}`,
          );
        } else {
          record.status = 'passed';
          log(
            `PASS ${scenario.id}: item=${stored.item.id} title=${JSON.stringify(
              stored.item.title,
            )} cover=${stored.item.cover} images=${(stored.item.inline_images ?? []).length} failed=${(stored.item.failed_images ?? []).length}`,
          );
        }
      } else {
        const card = await state.waitFor(
          async () => {
            const current = await popupState(popup.sid);
            return current.alerts.find(
              (entry) =>
                entry.className.includes('err') &&
                entry.title === scenario.expect.cardTitle &&
                entry.desc.includes(scenario.expect.cardDetail),
            );
          },
          `failure card ${scenario.id}`,
          30000,
          120,
        );
        await sleep(500);
        const afterItems = await findItems(state.hello.root);
        const popupSnapshot = await popupState(popup.sid);
        const storage = await sanitizedStorage(popup.sid);
        const storageText = JSON.stringify(storage);
        record.popup = popupSnapshot;
        record.storage = storage;
        record.checks = verifyFailureScenario(
          scenario,
          popupSnapshot,
          storage,
          beforeItems,
          afterItems,
          storageText,
        );
        assert.ok(card, '失败卡片应存在');
        record.status = 'passed';
        log(`PASS ${scenario.id}: failure card=${JSON.stringify(card.title)} detail=${JSON.stringify(card.desc)}`);
      }
    } catch (error) {
      record.error = error instanceof Error ? error.stack || error.message : String(error);
      record.status = 'failed';
      log(`FAIL ${scenario.id}: ${error instanceof Error ? error.message : String(error)}`);
      if (popup) {
        try {
          record.popup = await popupState(popup.sid);
          record.storage = await sanitizedStorage(popup.sid);
        } catch {
          // ignore
        }
      }
    } finally {
      evidence.scenarios.push(record);
      if (popup) {
        try {
          await state.cdp('Target.closeTarget', { targetId: popup.targetId });
        } catch {
          // ignore
        }
      }
    }
  }

  evidence.finishedAt = new Date().toISOString();
  const passedCount = evidence.scenarios.filter((entry) => entry.status === 'passed').length;
  const failedKnownGapCount = evidence.scenarios.filter(
    (entry) => entry.status === 'failed-known-gap',
  ).length;
  const hardFailedCount = evidence.scenarios.filter((entry) => entry.status === 'failed').length;
  evidence.checks = {
    allScenariosPassed:
      passedCount === evidence.scenarios.length &&
      failedKnownGapCount === 0 &&
      hardFailedCount === 0,
    passed: passedCount,
    failed: hardFailedCount,
    failedKnownGap: failedKnownGapCount,
    knownGapsTotal: evidence.knownGaps.length,
    total: evidence.scenarios.length,
    realExtensionPopupEntry: Boolean(extension.id) && paired,
    isolatedBridgeRandomPort: state.hello.port !== 47800 && Boolean(state.hello.root.includes(state.tmpRoot)),
    noExternalNetworkInProcesses: true,
  };
  evidence.logs = logs;
  evidence.harnessStderr = state.harnessStderr.slice(-2000);
  state.summary = evidence;
  if (!evidence.checks.allScenariosPassed) {
    throw new Error(
      `存在未通过场景或已知产品缺口：passed=${passedCount}/${evidence.scenarios.length}, failed=${hardFailedCount}, failedKnownGap=${failedKnownGapCount}`,
    );
  }
}

try {
  await bootstrap();
} catch (error) {
  state.exitCode = 1;
  log('FAILED', error instanceof Error ? error.stack ?? error.message : String(error));
  if (state.summary) {
    state.summary.error = String(error?.stack ?? error);
  } else {
    state.summary = {
      startedAt,
      finishedAt: new Date().toISOString(),
      error: String(error?.stack ?? error),
      logs,
      harnessStderr: state.harnessStderr.slice(-2000),
      chromeStderr: state.chromeStderr.slice(-2000),
    };
  }
} finally {
  try {
    await Promise.race([state.cdp?.('Browser.close'), sleep(1200)]);
  } catch {
    // ignore
  }
  try {
    state.ws?.close();
  } catch {
    // ignore
  }
  try {
    state.chromeProc?.kill('SIGTERM');
  } catch {
    // ignore
  }
  await sleep(400);
  if (state.chromeProc && state.chromeProc.exitCode === null) {
    try {
      state.chromeProc.kill('SIGKILL');
    } catch {
      // ignore
    }
  }
  try {
    await stopProxy();
  } catch {
    // ignore
  }
  if (state.harness && state.harness.exitCode === null) {
    try {
      state.harness.stdin.end();
    } catch {
      // ignore
    }
    await Promise.race([new Promise((resolve) => state.harness.once('exit', resolve)), sleep(2000)]);
    if (state.harness.exitCode === null) {
      try {
        state.harness.kill('SIGTERM');
      } catch {
        // ignore
      }
      await Promise.race([new Promise((resolve) => state.harness.once('exit', resolve)), sleep(1000)]);
      if (state.harness.exitCode === null) {
        try {
          state.harness.kill('SIGKILL');
        } catch {
          // ignore
        }
      }
    }
  }
  try {
    state.sampleServer?.closeAllConnections?.();
    state.sampleServer?.close();
  } catch {
    // ignore
  }
  const summary = state.summary ?? {
    startedAt,
    finishedAt: new Date().toISOString(),
    logs,
  };
  try {
    const safeSummary = sanitizeForEvidence(summary);
    const scenarioWrites = new Map();
    const evidenceTexts = [];
    for (const scenario of safeSummary.scenarios ?? []) {
      const dir = path.join(EVIDENCE, scenario.id);
      const files = {};
      if (scenario.contentMd) files['content.md'] = scenario.contentMd;
      if (scenario.snapshot?.html) files['snapshot.html'] = scenario.snapshot.html;
      if (typeof scenario.itemJsonRaw === 'string') files['item.json'] = scenario.itemJsonRaw;
      files['scenario-summary.json'] =
        JSON.stringify(
          {
            id: scenario.id,
            status: scenario.status,
            checks: scenario.checks,
            popup: scenario.popup,
            storage: scenario.storage,
            itemSummary: scenario.itemSummary,
            itemJsonRaw: scenario.itemJsonRaw,
            itemJsonSha256: scenario.itemJsonSha256,
            itemJsonBytes: scenario.itemJsonBytes,
            itemJsonPrivacyAudit: scenario.itemJsonPrivacyAudit,
            files: scenario.files,
            error: scenario.error,
          },
          null,
          2,
        ) + '\n';
      scenarioWrites.set(scenario.id, { dir, files });
      for (const text of Object.values(files)) evidenceTexts.push(text);
    }
    let finalSummaryJson = JSON.stringify(safeSummary, null, 2) + '\n';
    const scan = scanEvidenceText(finalSummaryJson + '\n' + evidenceTexts.join('\n'));
    const itemAudits = (safeSummary.scenarios ?? [])
      .map((scenario) => scenario.itemJsonPrivacyAudit)
      .filter(Boolean);
    const itemAuditPassed = itemAudits.every((audit) => audit.passed);
    const itemJsonScenarios = (safeSummary.scenarios ?? []).filter(
      (scenario) => typeof scenario.itemJsonRaw === 'string',
    ).length;
    safeSummary.privacyAudit = {
      passed: scan.passed && itemAuditPassed,
      noTokenOrCredentialInEvidence: scan.findings.every(
        (finding) => !/token|bridgeToken|bearer|pairing/.test(finding),
      ),
      noPrivatePathInEvidence: scan.findings.every((finding) => !/path|root|user-name|home/.test(finding)),
      findings: scan.findings,
      itemJsonAuditPassed: itemAuditPassed,
      itemJsonScenarios,
      rawBridgeSecretsChecked: state.rawSecrets.length,
      preservedItemJsonFiles: itemJsonScenarios,
      note: '逐场景保留真实落盘 item.json 原文件与 itemJsonSha256/outputHashes；检查不含 token/凭证、真实账号与私人路径。',
    };
    if (!safeSummary.privacyAudit.passed) {
      state.exitCode = 1;
      log(`PRIVACY-AUDIT-FAIL: ${JSON.stringify(safeSummary.privacyAudit)}`);
    }
    finalSummaryJson = JSON.stringify(safeSummary, null, 2) + '\n';
    await mkdir(EVIDENCE, { recursive: true });
    await writeFile(path.join(EVIDENCE, 'summary.json'), finalSummaryJson);
    await writeFile(path.join(EVIDENCE, 'run.log'), safeSummary.logs?.join('\n') + '\n' || logs.join('\n') + '\n');
    for (const [scenarioId, payload] of scenarioWrites) {
      await mkdir(payload.dir, { recursive: true });
      for (const [name, content] of Object.entries(payload.files)) {
        await writeFile(path.join(payload.dir, name), content);
      }
    }
  } catch (error) {
    console.error('failed to write evidence', error);
  }
  try {
    if (state.tmpRoot) await rm(state.tmpRoot, { recursive: true, force: true });
  } catch {
    // ignore
  }
  log('cleanup complete');
}
process.exit(state.exitCode);
