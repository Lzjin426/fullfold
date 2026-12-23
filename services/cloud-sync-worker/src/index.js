// Fullfold 自部署云同步 Worker 入口：固定 HTTP 路由、鉴权、DO 调用与 D1 目录投影。
// 不写 console 日志，不读取/持久化 IP 与原始 UA；错误只返回固定错误体。
import {
  MAX_OBJECT_BYTES,
  MAX_JSON_BODY_BYTES,
  MAX_PAIR_BODY_BYTES,
  PAIRING_SPEC,
  PROTOCOL_ID,
  SERVICE_NAME,
} from "./constants.js";
import {
  constantTimeEqual,
  deriveConnectionKey,
  generateAccountId,
  generateLibraryId,
  generatePairingCode,
  isPairingCodeFormat,
  parseBearerToken,
  sha256Hex,
} from "./auth.js";
import {
  createObjectStore,
  isPlainObject,
  isSha256Hex,
  isValidObjectKind,
  quotaLimitBytes,
  storageMode,
  validateObjectEnvelope,
} from "./objects.js";
import { errorResponse, jsonResponse } from "./errors.js";

export { LibraryDO } from "./head.js";
export { AccountDO } from "./account.js";
export { BlobsDO } from "./blobs.js";

export const ACCOUNT_DO_NAME = "main";
const OBJECT_ROUTE_RE = /^\/v1\/objects\/([^/]+)\/([^/]+)$/;

function currentNow(options) {
  return options && typeof options.now === "function" ? options.now() : Date.now();
}

async function doCall(namespace, name, path, body) {
  if (!namespace || typeof namespace.idFromName !== "function" || typeof namespace.get !== "function") {
    throw new Error("missing binding");
  }
  const stub = namespace.get(namespace.idFromName(name));
  const response = await stub.fetch(new Request(`https://do.internal${path}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  }));
  if (!response.ok) throw new Error("do call failed");
  return response.json();
}

function callAccount(env, path, body) {
  return doCall(env.ACCOUNT, ACCOUNT_DO_NAME, path, body);
}

function callLibrary(env, libraryId, path, body) {
  return doCall(env.LIBRARY, libraryId, path, body);
}

async function authenticate(request, env) {
  const token = parseBearerToken(request.headers.get("authorization"));
  if (typeof token !== "string" || !token.startsWith("qk_") || token.length < 20) {
    return null;
  }
  const qkSha256 = await sha256Hex(token);
  const result = await callAccount(env, "/authorize", { qkSha256 });
  if (!result || result.ok !== true) return null;
  return { accountId: result.accountId, libraryId: result.libraryId };
}

async function readBodyBytes(request, limit) {
  const declared = request.headers.get("content-length");
  if (declared !== null) {
    const length = Number(declared);
    if (Number.isFinite(length) && length > limit) return { ok: false, tooLarge: true };
  }
  if (!request.body) return { ok: true, bytes: new Uint8Array(0) };
  const reader = request.body.getReader();
  const chunks = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      const chunk = value instanceof Uint8Array ? value : new Uint8Array(value);
      total += chunk.byteLength;
      if (total > limit) {
        try {
          await reader.cancel();
        } catch {
          // 已超限，忽略取消失败。
        }
        return { ok: false, tooLarge: true };
      }
      chunks.push(chunk);
    }
  } catch {
    return { ok: false, readError: true };
  }
  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return { ok: true, bytes };
}

async function readJsonBody(request, limit) {
  const read = await readBodyBytes(request, limit);
  if (!read.ok) return read;
  let text;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(read.bytes);
  } catch {
    return { ok: false, invalidJson: true };
  }
  try {
    return { ok: true, value: JSON.parse(text) };
  } catch {
    return { ok: false, invalidJson: true };
  }
}

async function mirrorSetup(db, libraryId, accountId, nowMs) {
  if (!db || typeof db.prepare !== "function") return;
  try {
    await db.prepare(
      "INSERT INTO libraries (library_id, account_id, created_at_ms, updated_at_ms) VALUES (?, ?, ?, ?) ON CONFLICT(library_id) DO NOTHING",
    ).bind(libraryId, accountId, nowMs, nowMs).run();
  } catch {
    // D1 只是目录投影；失败不影响权威 DO 状态。
  }
}

async function mirrorHead(db, libraryId, accountId, head, commitInfo, nowMs) {
  if (!db || typeof db.prepare !== "function") return;
  try {
    await db.prepare(
      "INSERT INTO libraries (library_id, account_id, created_at_ms, updated_at_ms, head_id, head_seq, head_commit, head_tree, head_updated_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(library_id) DO UPDATE SET updated_at_ms = excluded.updated_at_ms, head_id = excluded.head_id, head_seq = excluded.head_seq, head_commit = excluded.head_commit, head_tree = excluded.head_tree, head_updated_ms = excluded.head_updated_ms",
    ).bind(
      libraryId,
      accountId,
      nowMs,
      nowMs,
      head.head_id,
      head.seq,
      head.commit,
      commitInfo.treeSha,
      head.updated_ms,
    ).run();
    await db.prepare(
      "INSERT INTO commit_history (library_id, seq, head_id, commit_sha, tree_sha, parents_json, device, time_ms, recorded_at_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(library_id, seq) DO NOTHING",
    ).bind(
      libraryId,
      head.seq,
      head.head_id,
      head.commit,
      commitInfo.treeSha,
      JSON.stringify(commitInfo.parents),
      commitInfo.device,
      commitInfo.timeMs,
      nowMs,
    ).run();
  } catch {
    // 目录投影失败不影响已成功的 head CAS。
  }
}

async function handleSetup(request, env, options) {
  if (typeof env.SETUP_TOKEN !== "string" || env.SETUP_TOKEN.length === 0) {
    return errorResponse("setup_disabled");
  }
  const provided = request.headers.get("x-setup-token");
  if (provided === null || !constantTimeEqual(provided, env.SETUP_TOKEN)) {
    return errorResponse("forbidden");
  }
  const nowMs = currentNow(options);
  const accountId = generateAccountId();
  const libraryId = generateLibraryId();
  const connectionKey = await deriveConnectionKey(env.SETUP_TOKEN, accountId);
  const qkSha256 = await sha256Hex(connectionKey);
  const result = await callAccount(env, "/setup", {
    accountId,
    libraryId,
    qkSha256,
    nowMs,
  });
  if (!result || result.ok !== true) {
    if (result && result.reason === "already_initialized") {
      return errorResponse("already_initialized");
    }
    return errorResponse("storage_error");
  }
  await mirrorSetup(env.DB, libraryId, accountId, nowMs);
  return jsonResponse(200, { connection_key: connectionKey });
}

async function handlePairingCodes(request, env, options) {
  const auth = await authenticate(request, env);
  if (!auth) return errorResponse("unauthorized");
  const code = generatePairingCode();
  const codeHash = await sha256Hex(code);
  const result = await callAccount(env, "/pairing-codes", {
    codeHash,
    nowMs: currentNow(options),
    ttlMs: PAIRING_SPEC.pairing_code_ttl_ms,
    maxActive: PAIRING_SPEC.max_active_codes_per_account,
  });
  if (result && result.ok === true) {
    return jsonResponse(201, { code, expires_at_ms: result.expiresAtMs });
  }
  if (result && result.reason === "too_many_pairing_codes") {
    return errorResponse("too_many_pairing_codes", { retryAfterMs: result.retryAfterMs });
  }
  return errorResponse("storage_error");
}

async function handlePair(request, env, options) {
  const read = await readJsonBody(request, MAX_PAIR_BODY_BYTES);
  if (!read.ok) {
    if (read.tooLarge) return errorResponse("too_large");
    return errorResponse("invalid_request");
  }
  const body = read.value;
  if (!isPlainObject(body)) return errorResponse("invalid_request");
  for (const key of Object.keys(body)) {
    if (key !== "code") return errorResponse("invalid_request");
  }
  if (!isPairingCodeFormat(body.code)) return errorResponse("pair_invalid");
  const codeHash = await sha256Hex(body.code);
  const result = await callAccount(env, "/pair", {
    codeHash,
    nowMs: currentNow(options),
  });
  if (result && result.ok === true && typeof result.qk === "string") {
    return jsonResponse(200, { connection_key: result.qk });
  }
  if (result && result.reason === "pair_expired") return errorResponse("pair_expired");
  if (result && result.reason === "pair_unavailable") return errorResponse("pair_unavailable");
  return errorResponse("pair_invalid");
}

async function handleHeadGet(request, env) {
  const auth = await authenticate(request, env);
  if (!auth) return errorResponse("unauthorized");
  const result = await callLibrary(env, auth.libraryId, "/head/get", {});
  if (!result || result.ok !== true) return errorResponse("storage_error");
  if (!result.head) return errorResponse("no_head");
  return jsonResponse(200, { head: result.head, etag: result.etag });
}

function parseIfMatch(value) {
  let raw = value.trim();
  if (raw.length >= 2 && raw.startsWith('"') && raw.endsWith('"')) {
    raw = raw.slice(1, -1);
  }
  return raw;
}

async function handleHeadPut(request, env, options) {
  const auth = await authenticate(request, env);
  if (!auth) return errorResponse("unauthorized");
  const read = await readJsonBody(request, MAX_JSON_BODY_BYTES);
  if (!read.ok) {
    if (read.tooLarge) return errorResponse("too_large");
    return errorResponse("invalid_request");
  }
  const body = read.value;
  if (!isPlainObject(body)) return errorResponse("invalid_request");
  for (const key of Object.keys(body)) {
    if (key !== "head" && key !== "expected_etag") return errorResponse("invalid_request");
  }
  let expectedEtag;
  let hasExpectedEtag;
  const ifMatch = request.headers.get("if-match");
  if (ifMatch !== null) {
    expectedEtag = parseIfMatch(ifMatch);
    hasExpectedEtag = true;
  } else if (Object.prototype.hasOwnProperty.call(body, "expected_etag")) {
    if (body.expected_etag !== null && typeof body.expected_etag !== "string") {
      return errorResponse("invalid_request");
    }
    expectedEtag = body.expected_etag;
    hasExpectedEtag = true;
  } else {
    expectedEtag = null;
    hasExpectedEtag = false;
  }
  const nowMs = currentNow(options);
  const result = await callLibrary(env, auth.libraryId, "/head/put", {
    head: body.head,
    expectedEtag,
    hasExpectedEtag,
    accountId: auth.accountId,
    nowMs,
  });
  if (result && result.ok === true && typeof result.etag === "string") {
    await mirrorHead(env.DB, auth.libraryId, auth.accountId, body.head, result.commit, nowMs);
    return jsonResponse(200, { etag: result.etag });
  }
  if (result && result.reason === "conflict") {
    return errorResponse("conflict", { current: result.current ?? null });
  }
  if (result && result.reason === "invalid_parent") return errorResponse("invalid_parent");
  if (result && result.reason === "invalid_head") return errorResponse("invalid_head");
  return errorResponse("storage_error");
}

async function handleObjectRoute(request, env, path, method, options) {
  const auth = await authenticate(request, env);
  if (!auth) return errorResponse("unauthorized");
  const match = OBJECT_ROUTE_RE.exec(path);
  if (!match) return errorResponse("not_found");
  const kind = match[1];
  const sha = match[2];
  if (!isValidObjectKind(kind) || !isSha256Hex(sha)) {
    return errorResponse("invalid_object_key");
  }
  if (method !== "HEAD" && method !== "GET" && method !== "PUT" && method !== "DELETE") {
    return errorResponse("method_not_allowed");
  }
  const store = createObjectStore(env, auth.accountId);
  const objectKey = `${kind}/${sha}`;

  if (method === "HEAD") {
    const info = await store.head(kind, sha);
    if (!info.exists) {
      return new Response(null, { status: 404, headers: { "cache-control": "no-store" } });
    }
    return new Response(null, {
      status: 200,
      headers: {
        "content-length": String(info.size),
        etag: `"${sha}"`,
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
      },
    });
  }

  if (method === "GET") {
    const bytes = await store.get(kind, sha);
    if (!bytes) return errorResponse("not_found");
    return new Response(bytes, {
      status: 200,
      headers: {
        "content-type": "application/octet-stream",
        "content-length": String(bytes.length),
        etag: `"${sha}"`,
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
      },
    });
  }

  if (method === "DELETE") {
    try {
      await store.delete(kind, sha);
    } catch {
      return errorResponse("storage_error");
    }
    try {
      const released = await callAccount(env, "/objects/release", { objectKey });
      if (!released || released.ok !== true) return errorResponse("storage_error");
    } catch {
      return errorResponse("storage_error");
    }
    return jsonResponse(200, { ok: true });
  }

  const read = await readBodyBytes(request, MAX_OBJECT_BYTES);
  if (!read.ok) {
    if (read.tooLarge) return errorResponse("too_large");
    return errorResponse("invalid_request");
  }
  const checked = await validateObjectEnvelope(kind, sha, read.bytes);
  if (!checked.ok) return errorResponse("invalid_object");
  const existing = await store.head(kind, sha);
  if (existing.exists) return jsonResponse(200, { ok: true, etag: sha });
  const reserve = await callAccount(env, "/objects/reserve", {
    objectKey,
    sizeBytes: read.bytes.length,
    limitBytes: quotaLimitBytes(env),
    nowMs: currentNow(options),
  });
  if (!reserve || reserve.ok !== true) {
    if (reserve && reserve.reason === "quota_exceeded") {
      return errorResponse("quota_exceeded");
    }
    return errorResponse("storage_error");
  }
  try {
    await store.put(kind, sha, read.bytes);
  } catch {
    if (reserve.created) {
      try {
        await callAccount(env, "/objects/release", { objectKey });
      } catch {
        // 存储失败后的补偿释放失败不回显细节；后续重复 DELETE 可清理。
      }
    }
    return errorResponse("storage_error");
  }
  return jsonResponse(reserve.created ? 201 : 200, { ok: true, etag: sha });
}

export async function handleRequest(request, env, ctx = {}, options = {}) {
  try {
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    if (path === "/v1/health") {
      if (method !== "GET") return errorResponse("method_not_allowed");
      return jsonResponse(200, {
        ok: true,
        service: SERVICE_NAME,
        protocol: PROTOCOL_ID,
        storage: storageMode(env),
      });
    }
    if (path === "/v1/setup") {
      if (method !== "POST") return errorResponse("method_not_allowed");
      return await handleSetup(request, env, options);
    }
    if (path === "/v1/pair") {
      if (method !== "POST") return errorResponse("method_not_allowed");
      return await handlePair(request, env, options);
    }
    if (path === "/v1/pairing-codes") {
      if (method !== "POST") return errorResponse("method_not_allowed");
      return await handlePairingCodes(request, env, options);
    }
    if (path === "/v1/head") {
      if (method === "GET") return await handleHeadGet(request, env);
      if (method === "PUT") return await handleHeadPut(request, env, options);
      return errorResponse("method_not_allowed");
    }
    if (path === "/v1/objects" || path.startsWith("/v1/objects/")) {
      return await handleObjectRoute(request, env, path, method, options);
    }
    return errorResponse("not_found");
  } catch {
    return errorResponse("storage_error");
  }
}

export function createWorker({ now = () => Date.now() } = {}) {
  return {
    async fetch(request, env, ctx = {}) {
      return handleRequest(request, env, ctx, { now });
    },
  };
}

export default createWorker();
