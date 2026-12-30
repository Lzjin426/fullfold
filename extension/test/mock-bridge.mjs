#!/usr/bin/env node
/**
 * Fullfold 本地桥的假实现，用于扩展联调与自动化测试。
 * 协议见 extension/README.md（本地桥 /v1/*）与 crates/bridge/src/http.rs：
 *   GET  /v1/health  （无需鉴权；协议 4，含 capabilities.video_capture）
 *   POST /v1/pair    {"code":"123456"} -> {"token":"<hex>"}
 *   POST /v1/pair/request / GET /v1/pair/request/<id> （方案 A 自动配对）
 *   GET  /v1/status  （Bearer）
 *   POST /v1/capture （Bearer，收到后打印 payload）
 *   POST /v1/capture/video （Bearer，<16KB 元数据）-> 202 {job_id, need_session?}
 *   POST /v1/video/session-cookies （Bearer）-> 204；只记平台与字节数，绝不记录内容
 *
 * 用法：
 *   node test/mock-bridge.mjs [--code 123456] [--library lib-demo] [--port 47800] [--no-library] [--no-video]
 */
import crypto from 'node:crypto';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_PORTS = [47800, 47801, 47802, 47803, 47804, 47805, 47806, 47807, 47808, 47809];
// 必须与真桥 `crates/bridge/src/lib.rs` 的 MAX_BODY_BYTES 及扩展 `src/lib/payload.ts`
// 的 MAX_BODY_BYTES 一致；`python3 scripts/payload_limits.py` 会拦截漏同步。
const MAX_BODY_BYTES = 64 * 1024 * 1024;
// 视频元数据上限：与 `crates/bridge/src/video.rs` 和 `extension/src/lib/video.ts` 一致。
const MAX_VIDEO_BYTES = 16 * 1024;
const HANDLED = Symbol('handled');
const VIDEO_PLATFORMS = new Set(['x', 'weibo', 'xiaohongshu', 'generic']);

function randomCode() {
  return String(crypto.randomInt(0, 1_000_000)).padStart(6, '0');
}

function sendJson(res, status, body) {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': Buffer.byteLength(payload),
    'Cache-Control': 'no-store',
    // 与真桥 crates/bridge/src/http.rs 的 CORS 头保持一致：浏览器扩展页
    // （chrome-extension://…）跨源访问 127.0.0.1 必须先过预检。
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Headers':
      'Authorization, Content-Type, X-Fullfold-Meta, X-Fullfold-Extension, X-Fullfold-Browser, X-Fullfold-Client',
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
    'Access-Control-Allow-Private-Network': 'true',
    Connection: 'close',
  });
  res.end(payload);
}

function sendNoContent(res) {
  res.writeHead(204, {
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Headers':
      'Authorization, Content-Type, X-Fullfold-Meta, X-Fullfold-Extension, X-Fullfold-Browser, X-Fullfold-Client',
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
    'Access-Control-Allow-Private-Network': 'true',
    Connection: 'close',
    'Content-Length': '0',
  });
  res.end();
}

function listen(server, port) {
  return new Promise((resolve, reject) => {
    const onError = (error) => {
      server.off('listening', onListening);
      reject(error);
    };
    const onListening = () => {
      server.off('error', onError);
      resolve();
    };
    server.once('error', onError);
    server.once('listening', onListening);
    server.listen(port, '127.0.0.1');
  });
}

async function listenOnFirstFreePort(server, ports) {
  for (const port of ports) {
    try {
      await listen(server, port);
      return port;
    } catch (error) {
      if (error.code !== 'EADDRINUSE') throw error;
    }
  }
  throw new Error('47800–47809 端口全部被占用');
}

async function readJsonWithSize(req, res) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > MAX_BODY_BYTES) {
      sendJson(res, 413, { error: 'too_large' });
      return HANDLED;
    }
    chunks.push(chunk);
  }
  const raw = Buffer.concat(chunks);
  try {
    return { body: JSON.parse(raw.toString('utf8')), size: raw.length };
  } catch {
    sendJson(res, 400, { error: 'bad_json' });
    return HANDLED;
  }
}

async function readJson(req, res) {
  const result = await readJsonWithSize(req, res);
  return result === HANDLED ? HANDLED : result.body;
}

function tokenFrom(req) {
  const header = req.headers.authorization || '';
  const match = /^Bearer\s+(.+)$/i.exec(header);
  return match ? match[1].trim() : null;
}

export async function startMockBridge(options = {}) {
  const code = options.code ?? randomCode();
  const library = Object.prototype.hasOwnProperty.call(options, 'library') ? options.library : 'lib-demo';
  const captures = [];
  const pairRequests = [];
  /** 视频元数据受理记录（无视频字节、无 Cookie）。 */
  const videoCaptures = [];
  /** 会话端点只记 {platform, bytes}：测试据此断言 Cookie 内容没有进入任何存储。 */
  const sessionRequests = [];
  const tokens = new Set();
  /** 方案 A：当前待确认/已处理的自动配对请求（单槽位，60 秒过期）。 */
  let pairRequest = null;
  let pairSeq = 0;
  const pairRequestLog = [];
  const pairRequestTtlMs = options.pairRequestTtlMs ?? 60_000;
  const pairRequestCooldownMs = options.pairRequestCooldownMs ?? 1_500;
  let lastPairCreatedAt = 0;
  const isExtensionCaller = (req) => {
    const origin = String(req.headers.origin ?? '').trim().toLowerCase();
    if (origin) {
      return (
        origin.startsWith('chrome-extension://') ||
        origin.startsWith('moz-extension://') ||
        origin.startsWith('safari-web-extension://') ||
        origin.startsWith('extension://')
      );
    }
    return String(req.headers['x-fullfold-client'] ?? '').toLowerCase() === 'extension';
  };
  let inbox = typeof options.inbox === 'number' ? options.inbox : 0;
  let itemSeq = 0;
  let videoSeq = 0;
  const protocol = options.protocol ?? 4;
  const edition = options.edition ?? 'release';
  const extensionVersion = options.extensionVersion ?? null;
  const minExtensionVersion = options.minExtensionVersion ?? null;
  const videoCapture = options.videoCapture ?? true;
  const videoDragDownload = options.videoDragDownload ?? videoCapture;

  function logCapture(record) {
    console.log(`\n[mock] ── 收到捕获 #${captures.length}（kind=${record.kind}） ──`);
    console.log(JSON.stringify(record.body, null, 2));
  }

  async function handleRequest(req, res) {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    const pathname = url.pathname;

    if (req.method === 'OPTIONS') {
      return sendNoContent(res);
    }

    if (req.method === 'GET' && pathname === '/v1/health') {
      return sendJson(res, 200, {
        app: 'fullfold',
        protocol,
        edition,
        ...(extensionVersion ? { extension_version: extensionVersion } : {}),
        ...(minExtensionVersion ? { min_extension_version: minExtensionVersion } : {}),
        library,
        inbox,
        capabilities: { video_capture: videoCapture, video_drag_download: videoDragDownload, auto_pair: true },
      });
    }

    if (pathname === '/v1/pair/request' && req.method === 'POST') {
      if (!isExtensionCaller(req)) {
        return sendJson(res, 403, { error: 'forbidden_origin' });
      }
      const body = await readJson(req, res);
      if (body === HANDLED) return;
      const requestId = typeof body?.request_id === 'string' ? body.request_id : '';
      const browser = typeof body?.browser === 'string' ? body.browser.trim().toLowerCase() : '';
      if (!/^[A-Za-z0-9_-]{8,64}$/.test(requestId)) {
        return sendJson(res, 400, { error: 'bad_request_id' });
      }
      if (!browser) return sendJson(res, 400, { error: 'bad_browser' });
      const now = Date.now();
      if (pairRequest && now >= pairRequest.expiresAt) pairRequest = null;
      if (pairRequest && pairRequest.requestId === requestId) {
        return sendJson(res, 202, { request_id: requestId, status: 'pending', expires_in: 60 });
      }
      if (pairRequest && pairRequest.status === 'pending') {
        return sendJson(res, 409, { error: 'pair_request_pending' });
      }
      if (now - lastPairCreatedAt < pairRequestCooldownMs) {
        return sendJson(res, 429, { error: 'rate_limited' });
      }
      lastPairCreatedAt = now;
      pairRequest = {
        requestId,
        browser,
        extensionVersion: typeof body?.extension_version === 'string' ? body.extension_version : null,
        status: 'pending',
        token: null,
        expiresAt: now + pairRequestTtlMs,
      };
      pairRequestLog.push({ requestId, browser });
      console.log(`[mock] 收到自动配对请求 ${requestId}（${browser}）`);
      return sendJson(res, 202, { request_id: requestId, status: 'pending', expires_in: 60 });
    }

    if (req.method === 'GET' && pathname.startsWith('/v1/pair/request/')) {
      if (!isExtensionCaller(req)) {
        return sendJson(res, 403, { error: 'forbidden_origin' });
      }
      const requestId = decodeURIComponent(pathname.slice('/v1/pair/request/'.length));
      if (!pairRequest || pairRequest.requestId !== requestId) {
        return sendJson(res, 404, { error: 'not_found' });
      }
      if (Date.now() >= pairRequest.expiresAt) {
        return sendJson(res, 200, { status: 'expired' });
      }
      if (pairRequest.status === 'approved') {
        return sendJson(res, 200, { status: 'approved', token: pairRequest.token });
      }
      if (pairRequest.status === 'rejected') {
        return sendJson(res, 200, { status: 'rejected' });
      }
      return sendJson(res, 200, { status: 'pending' });
    }

    if (req.method === 'POST' && pathname === '/v1/pair') {
      const body = await readJson(req, res);
      if (body === HANDLED) return;
      pairRequests.push(typeof body?.code === 'string' ? body.code : '');
      if (typeof body?.code === 'string' && body.code === code) {
        const token = crypto.randomBytes(32).toString('hex');
        tokens.add(token);
        console.log(`[mock] 配对成功（配对码 ${code}），令牌 ${token.slice(0, 8)}…`);
        return sendJson(res, 200, { token });
      }
      console.log('[mock] 配对失败：配对码不正确');
      return sendJson(res, 401, { error: 'bad_code' });
    }

    if (req.method === 'POST' && pathname === '/v1/disconnect') {
      const token = tokenFrom(req);
      if (!token || !tokens.has(token)) {
        return sendJson(res, 401, { error: 'unauthorized' });
      }
      tokens.delete(token);
      return sendNoContent(res);
    }

    if (
      pathname === '/v1/status' ||
      pathname === '/v1/capture' ||
      pathname === '/v1/capture/video' ||
      pathname === '/v1/video/session-cookies'
    ) {
      const token = tokenFrom(req);
      if (!token || !tokens.has(token)) {
        return sendJson(res, 401, { error: 'unauthorized' });
      }
    }

    if (req.method === 'GET' && pathname === '/v1/status') {
      return sendJson(res, 200, { library, inbox, version: '0.2.0' });
    }

    if (req.method === 'POST' && pathname === '/v1/capture') {
      if (library === null) return sendJson(res, 409, { error: 'no_library' });
      const body = await readJson(req, res);
      if (body === HANDLED) return;
      const kind = body?.kind;
      if (kind !== 'images' && kind !== 'article') {
        return sendJson(res, 422, { error: 'unsupported' });
      }
      if (kind === 'images' && !Array.isArray(body.images)) {
        return sendJson(res, 400, { error: 'bad_json' });
      }
      if (kind === 'article' && typeof body.article !== 'object') {
        return sendJson(res, 400, { error: 'bad_json' });
      }
      const accepted = kind === 'images' ? body.images.length : 1;
      inbox += accepted;
      const items = Array.from({ length: accepted }, () => `cap_${++itemSeq}`);
      const record = { at: Date.now(), kind, body, rawBody: JSON.stringify(body) };
      captures.push(record);
      logCapture(record);
      return sendJson(res, 200, { accepted, duplicates: 0, failed: [], items });
    }

    if (req.method === 'POST' && pathname === '/v1/capture/video') {
      if (library === null) return sendJson(res, 409, { error: 'no_library' });
      const parsed = await readJsonWithSize(req, res);
      if (parsed === HANDLED) return;
      if (parsed.size > MAX_VIDEO_BYTES) {
        return sendJson(res, 413, { error: 'too_large' });
      }
      const body = parsed.body;
      if (
        typeof body?.page_url !== 'string' ||
        !/^https?:\/\//i.test(body.page_url) ||
        typeof body.title !== 'string' ||
        typeof body.captured_at !== 'string' ||
        !VIDEO_PLATFORMS.has(body.platform)
      ) {
        return sendJson(res, 400, { error: 'bad_json' });
      }
      for (const field of ['media_url', 'poster']) {
        if (body[field] !== undefined && (typeof body[field] !== 'string' || !/^https?:\/\//i.test(body[field]))) {
          return sendJson(res, 400, { error: field === 'media_url' ? 'bad_media_url' : 'bad_poster_url' });
        }
      }
      if (body.auto_download !== undefined && typeof body.auto_download !== 'boolean') {
        return sendJson(res, 400, { error: 'bad_json' });
      }
      const record = { at: Date.now(), body };
      videoCaptures.push(record);
      const job_id = `mock-vjob-${++videoSeq}`;
      const need_session = body.platform === 'xiaohongshu' ? { need_session: 'xiaohongshu' } : {};
      console.log(`\n[mock] ── 收到视频元数据 #${videoCaptures.length}（platform=${body.platform}） ──`);
      console.log(JSON.stringify(body, null, 2));
      return sendJson(res, 202, { job_id, ...need_session });
    }

    if (req.method === 'POST' && pathname === '/v1/video/session-cookies') {
      const parsed = await readJsonWithSize(req, res);
      if (parsed === HANDLED) return;
      if (parsed.size > MAX_VIDEO_BYTES) {
        return sendJson(res, 413, { error: 'too_large' });
      }
      const body = parsed.body;
      if (body?.platform !== 'xiaohongshu') {
        return sendJson(res, 400, { error: 'unsupported_platform' });
      }
      if (typeof body.cookie_header !== 'string' || body.cookie_header.length === 0) {
        return sendJson(res, 400, { error: 'missing_cookie_header' });
      }
      if (/[\r\n\0]/.test(body.cookie_header)) {
        return sendJson(res, 400, { error: 'bad_cookie_header' });
      }
      // 与真桥一致：只记平台与字节数，不保存、不打印 Cookie 内容。
      sessionRequests.push({ platform: body.platform, bytes: Buffer.byteLength(body.cookie_header) });
      console.log(`[mock] 收到一次性会话（platform=${body.platform}，${Buffer.byteLength(body.cookie_header)} 字节，不记录内容）`);
      return sendNoContent(res);
    }

    return sendJson(res, 404, { error: 'not_found' });
  }

  const server = http.createServer((req, res) => {
    void handleRequest(req, res).catch((error) => {
      console.error('[mock] 处理请求出错：', error);
      try {
        sendJson(res, 500, { error: 'internal' });
      } catch {
        // 响应可能已经发出
      }
    });
  });

  const listenPort = await listenOnFirstFreePort(
    server,
    options.port !== undefined ? [options.port] : DEFAULT_PORTS,
  );
  const address = server.address();
  const port = typeof address === 'object' && address ? address.port : listenPort;

  return {
    port,
    code,
    captures,
    pairRequests,
    videoCaptures,
    sessionRequests,
    pairRequestLog,
    approvePairRequest(requestId) {
      if (!pairRequest || pairRequest.requestId !== requestId) return false;
      if (pairRequest.status !== 'pending') return false;
      const token = crypto.randomBytes(32).toString('hex');
      tokens.add(token);
      pairRequest.status = 'approved';
      pairRequest.token = token;
      return true;
    },
    rejectPairRequest(requestId) {
      if (!pairRequest || pairRequest.requestId !== requestId) return false;
      if (pairRequest.status !== 'pending') return false;
      pairRequest.status = 'rejected';
      return true;
    },
    async close() {
      await new Promise((resolve) => {
        server.closeAllConnections?.();
        server.close(() => resolve());
      });
    },
  };
}

const invoked = process.argv[1] ? path.resolve(process.argv[1]) : '';
const self = path.resolve(fileURLToPath(import.meta.url));
if (invoked && invoked.toLowerCase() === self.toLowerCase()) {
  const args = process.argv.slice(2);
  const flag = (name) => {
    const index = args.indexOf(name);
    return index >= 0 ? args[index + 1] : undefined;
  };
  const portArg = flag('--port');
  const codeArg = flag('--code');
  const libraryArg = args.includes('--no-library') ? null : flag('--library');
  const extensionVersionArg = flag('--extension-version');
  const minExtensionVersionArg = flag('--min-extension-version');
  const bridge = await startMockBridge({
    port: portArg ? Number(portArg) : undefined,
    code: codeArg,
    ...(libraryArg !== undefined ? { library: libraryArg } : {}),
    ...(extensionVersionArg ? { extensionVersion: extensionVersionArg } : {}),
    ...(minExtensionVersionArg ? { minExtensionVersion: minExtensionVersionArg } : {}),
    ...(args.includes('--no-video') ? { videoCapture: false } : {}),
  });
  console.log('\n[mock] Fullfold mock bridge 已启动');
  console.log(`[mock] 地址: http://127.0.0.1:${bridge.port}`);
  console.log(`[mock] 配对码: ${bridge.code}`);
  console.log('[mock] 在扩展弹窗输入配对码后存图/存文章，这里会打印收到的 payload。Ctrl+C 退出。');
  const shutdown = () => {
    void bridge.close().then(() => process.exit(0));
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}
