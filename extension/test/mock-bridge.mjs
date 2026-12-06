#!/usr/bin/env node
/**
 * Fullfold 本地桥的假实现，用于扩展联调与自动化测试。
 * 协议见 docs/CONTRACT-v4.md §1：
 *   GET  /v1/health  （无需鉴权）
 *   POST /v1/pair    {"code":"123456"} -> {"token":"<hex>"}
 *   GET  /v1/status  （Bearer）
 *   POST /v1/capture （Bearer，收到后打印 payload）
 *   POST /v1/capture/video （Bearer，协议 2：原始视频字节 + Content-Length + X-Fullfold-Meta；协议 3：meta 可带 attach_to/slot/name 附加进文章）
 *
 * 用法：
 *   node test/mock-bridge.mjs [--code 123456] [--library lib-demo] [--port 47800] [--no-library]
 */
import crypto from 'node:crypto';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_PORTS = [47800, 47801, 47802, 47803, 47804, 47805, 47806, 47807, 47808, 47809];
const MAX_BODY_BYTES = 8 * 1024 * 1024;
const MAX_VIDEO_BYTES = 1024 * 1024 * 1024;
const HANDLED = Symbol('handled');

function randomCode() {
  return String(crypto.randomInt(0, 1_000_000)).padStart(6, '0');
}

function sendJson(res, status, body) {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': Buffer.byteLength(payload),
    'Cache-Control': 'no-store',
  });
  res.end(payload);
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

async function readJson(req, res) {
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
  try {
    return JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    sendJson(res, 400, { error: 'bad_json' });
    return HANDLED;
  }
}

/** X-Fullfold-Meta：UTF-8 JSON 的标准 base64；解析失败返回 null */
function decodeMeta(header) {
  if (typeof header !== 'string' || header.length === 0) return null;
  try {
    const meta = JSON.parse(Buffer.from(header, 'base64').toString('utf8'));
    const valid =
      typeof meta === 'object' &&
      meta !== null &&
      typeof meta.page_url === 'string' &&
      typeof meta.page_title === 'string' &&
      typeof meta.video_url === 'string';
    return valid ? meta : null;
  } catch {
    return null;
  }
}

/** 读取原始字节，超过 limit 时返回 HANDLED（已回 413） */
async function readRaw(req, res, limit) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > limit) {
      sendJson(res, 413, { error: 'too_large' });
      return HANDLED;
    }
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

function tokenFrom(req) {
  const header = req.headers.authorization || '';
  const match = /^Bearer\s+(.+)$/i.exec(header);
  return match ? match[1].trim() : null;
}

export async function startMockBridge(options = {}) {
  const code = options.code ?? randomCode();
  const library = Object.prototype.hasOwnProperty.call(options, 'library') ? options.library : 'lib-demo';
  const protocol = typeof options.protocol === 'number' ? options.protocol : 3;
  const maxVideoBytes = typeof options.maxVideoBytes === 'number' ? options.maxVideoBytes : MAX_VIDEO_BYTES;
  const captures = [];
  const pairRequests = [];
  const tokens = new Set();
  let inbox = typeof options.inbox === 'number' ? options.inbox : 0;
  let itemSeq = 0;

  function logCapture(record) {
    console.log(`\n[mock] ── 收到捕获 #${captures.length}（kind=${record.kind}） ──`);
    console.log(JSON.stringify(record.body, null, 2));
    if (record.kind === 'video') console.log(`[mock] 视频 ${record.bytes} 字节（${record.contentType}）`);
  }

  async function handleVideo(req, res) {
    if (protocol < 2) return sendJson(res, 404, { error: 'not_found' });
    const token = tokenFrom(req);
    if (!token || !tokens.has(token)) return sendJson(res, 401, { error: 'bad_token' });
    const lengthHeader = req.headers['content-length'];
    if (lengthHeader === undefined) return sendJson(res, 400, { error: 'missing_content_length' });
    const declared = Number(lengthHeader);
    if (!Number.isFinite(declared) || declared < 0) return sendJson(res, 400, { error: 'bad_request' });
    if (declared > maxVideoBytes) return sendJson(res, 413, { error: 'too_large' });
    const meta = decodeMeta(req.headers['x-fullfold-meta']);
    if (!meta) return sendJson(res, 400, { error: 'bad_meta' });
    const contentType = String(req.headers['content-type'] || '');
    if (library === null) return sendJson(res, 409, { error: 'no_library' });
    const body = await readRaw(req, res, maxVideoBytes);
    if (body === HANDLED) return;
    if (!contentType.startsWith('video/') || body.length === 0) {
      return sendJson(res, 422, { error: 'not_video' });
    }
    inbox += 1;
    const record = { at: Date.now(), kind: 'video', body: meta, rawBody: '', bytes: body.length, contentType };
    captures.push(record);
    logCapture(record);
    // 协议 3：附加进文章时报告里的条目就是文章本身
    const itemId = typeof meta.attach_to === 'string' ? meta.attach_to : `cap_${++itemSeq}`;
    return sendJson(res, 200, { accepted: 1, duplicates: 0, failed: [], items: [itemId] });
  }

  async function handleRequest(req, res) {
    const url = new URL(req.url ?? '/', 'http://127.0.0.1');
    const pathname = url.pathname;

    if (req.method === 'GET' && pathname === '/v1/health') {
      return sendJson(res, 200, { app: 'fullfold', protocol, library, inbox });
    }

    if (req.method === 'POST' && pathname === '/v1/capture/video') {
      return handleVideo(req, res);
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

    if (pathname === '/v1/status' || pathname === '/v1/capture') {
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

  const port = await listenOnFirstFreePort(server, options.port ? [options.port] : DEFAULT_PORTS);

  return {
    port,
    code,
    captures,
    pairRequests,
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
  const bridge = await startMockBridge({
    port: portArg ? Number(portArg) : undefined,
    code: codeArg,
    ...(libraryArg !== undefined ? { library: libraryArg } : {}),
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
