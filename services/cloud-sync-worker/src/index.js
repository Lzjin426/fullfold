// Fullfold 自部署云同步 Worker 入口：固定 HTTP 路由、鉴权、DO 调用与 D1 目录投影。
// 不写 console 日志，不读取/持久化 IP 与原始 UA；错误只返回固定错误体。
import {
  MAX_CATALOG_BODY_BYTES,
  MAX_OBJECT_BYTES,
  MAX_JSON_BODY_BYTES,
  MAX_PAIR_BODY_BYTES,
  MOBILE_SPEC,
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
  MAX_MOBILE_LABEL_LENGTH,
  generateMobileToken,
  generateMobileTokenId,
  isMobileReadonlyAllowed,
  isMobileToken,
  isMobileTokenFormat,
  isMobileTokenIdFormat,
} from "./mobile.js";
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
const MOBILE_TOKEN_ROUTE_RE = /^\/v1\/mobile\/tokens\/([^/]+)$/;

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

async function authenticateQk(request, env) {
  const token = parseBearerToken(request.headers.get("authorization"));
  if (typeof token !== "string" || !token.startsWith("qk_") || token.length < 20) {
    return null;
  }
  const qkSha256 = await sha256Hex(token);
  const result = await callAccount(env, "/authorize", { qkSha256 });
  if (!result || result.ok !== true) return null;
  return { kind: "qk", accountId: result.accountId, libraryId: result.libraryId };
}

async function authenticateMobileToken(token, env, nowMs) {
  if (!isMobileTokenFormat(token)) return { error: "unauthorized" };
  const qmSha256 = await sha256Hex(token);
  const result = await callAccount(env, "/mobile/authorize", { qmSha256, nowMs });
  if (result && result.ok === true) {
    return {
      auth: {
        kind: "qm",
        accountId: result.accountId,
        libraryId: result.libraryId,
        tokenId: result.tokenId,
        scope: "read",
      },
    };
  }
  if (result && result.reason === "token_revoked") return { error: "token_revoked" };
  return { error: "unauthorized" };
}

async function resolveAuth(request, env, mobileAuth) {
  if (mobileAuth) return mobileAuth;
  return await authenticateQk(request, env);
}

// 变更路由只认完整 qk_；qm_ 即使在白名单外被漏放也返回 403 forbidden_readonly。
async function requireQkAuth(request, env, mobileAuth) {
  const auth = await resolveAuth(request, env, mobileAuth);
  if (!auth) return { error: "unauthorized" };
  if (auth.kind !== "qk") return { error: "forbidden_readonly" };
  return { auth };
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

async function handlePairingCodes(request, env, options, mobileAuth) {
  const gate = await requireQkAuth(request, env, mobileAuth);
  if (gate.error) return errorResponse(gate.error);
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

async function handleHeadGet(request, env, mobileAuth) {
  const auth = await resolveAuth(request, env, mobileAuth);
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

function resolveExpectedEtag(request, body) {
  const ifMatch = request.headers.get("if-match");
  if (ifMatch !== null) {
    return { ok: true, expectedEtag: parseIfMatch(ifMatch), hasExpectedEtag: true };
  }
  if (Object.prototype.hasOwnProperty.call(body, "expected_etag")) {
    if (body.expected_etag !== null && typeof body.expected_etag !== "string") {
      return { ok: false };
    }
    return { ok: true, expectedEtag: body.expected_etag, hasExpectedEtag: true };
  }
  return { ok: true, expectedEtag: null, hasExpectedEtag: false };
}

async function handleHeadPut(request, env, options, mobileAuth) {
  const gate = await requireQkAuth(request, env, mobileAuth);
  if (gate.error) return errorResponse(gate.error);
  const auth = gate.auth;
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
  const expected = resolveExpectedEtag(request, body);
  if (!expected.ok) return errorResponse("invalid_request");
  const nowMs = currentNow(options);
  const result = await callLibrary(env, auth.libraryId, "/head/put", {
    head: body.head,
    expectedEtag: expected.expectedEtag,
    hasExpectedEtag: expected.hasExpectedEtag,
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

async function handleObjectRoute(request, env, path, method, options, mobileAuth) {
  const isWrite = method === "PUT" || method === "DELETE";
  let auth;
  if (isWrite) {
    const gate = await requireQkAuth(request, env, mobileAuth);
    if (gate.error) return errorResponse(gate.error);
    auth = gate.auth;
  } else {
    auth = await resolveAuth(request, env, mobileAuth);
    if (!auth) return errorResponse("unauthorized");
  }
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

// ---------------------------------------------------------------- catalog 与手机只读凭据

// 只读库身份：qk_ 与有效 qm_ 均可读取服务端签发的 library_id（catalog 与手机配对共用同一 id）。
async function handleLibraryGet(request, env, mobileAuth) {
  const auth = await resolveAuth(request, env, mobileAuth);
  if (!auth) return errorResponse("unauthorized");
  return jsonResponse(200, { library_id: auth.libraryId });
}

async function handleCatalogGet(request, env, mobileAuth) {
  const auth = await resolveAuth(request, env, mobileAuth);
  if (!auth) return errorResponse("unauthorized");
  const result = await callLibrary(env, auth.libraryId, "/catalog/get", {});
  if (!result || result.ok !== true) return errorResponse("storage_error");
  if (!result.manifest) return errorResponse("no_catalog");
  return jsonResponse(200, { manifest: result.manifest, etag: result.etag });
}

async function handleCatalogPut(request, env, options, mobileAuth) {
  const gate = await requireQkAuth(request, env, mobileAuth);
  if (gate.error) return errorResponse(gate.error);
  const auth = gate.auth;
  const read = await readJsonBody(request, MAX_CATALOG_BODY_BYTES);
  if (!read.ok) {
    if (read.tooLarge) return errorResponse("too_large");
    return errorResponse("invalid_request");
  }
  const body = read.value;
  if (!isPlainObject(body)) return errorResponse("invalid_request");
  for (const key of Object.keys(body)) {
    if (key !== "manifest" && key !== "expected_etag") return errorResponse("invalid_request");
  }
  const expected = resolveExpectedEtag(request, body);
  if (!expected.ok) return errorResponse("invalid_request");
  const result = await callLibrary(env, auth.libraryId, "/catalog/put", {
    manifest: body.manifest,
    expectedEtag: expected.expectedEtag,
    hasExpectedEtag: expected.hasExpectedEtag,
    libraryId: auth.libraryId,
    nowMs: currentNow(options),
  });
  if (result && result.ok === true && typeof result.etag === "string") {
    return jsonResponse(200, { etag: result.etag });
  }
  if (result && result.reason === "conflict") {
    return errorResponse("conflict", { current: result.current ?? null, etag: result.etag ?? null });
  }
  if (result && result.reason === "invalid_catalog") return errorResponse("invalid_catalog");
  if (result && result.reason === "invalid_request") return errorResponse("invalid_request");
  return errorResponse("storage_error");
}

async function handleMobilePair(request, env, options) {
  const read = await readJsonBody(request, MAX_PAIR_BODY_BYTES);
  if (!read.ok) {
    if (read.tooLarge) return errorResponse("too_large");
    return errorResponse("invalid_request");
  }
  const body = read.value;
  if (!isPlainObject(body)) return errorResponse("invalid_request");
  for (const key of Object.keys(body)) {
    if (key !== "code" && key !== "label") return errorResponse("invalid_request");
  }
  if (
    body.label !== undefined
    && (typeof body.label !== "string" || body.label.length > MAX_MOBILE_LABEL_LENGTH)
  ) {
    return errorResponse("invalid_request");
  }
  if (!isPairingCodeFormat(body.code)) return errorResponse("pair_invalid");
  const token = generateMobileToken();
  const tokenId = generateMobileTokenId();
  const codeHash = await sha256Hex(body.code);
  const qmSha256 = await sha256Hex(token);
  const result = await callAccount(env, "/mobile/pair", {
    codeHash,
    qmSha256,
    tokenId,
    label: body.label === undefined ? null : body.label,
    nowMs: currentNow(options),
    maxActive: MOBILE_SPEC.max_active_tokens_per_account,
  });
  if (result && result.ok === true) {
    return jsonResponse(201, {
      token,
      token_id: result.tokenId,
      scope: result.scope,
      library_id: result.libraryId,
      created_at_ms: result.createdAtMs,
    });
  }
  if (result && result.reason === "pair_expired") return errorResponse("pair_expired");
  if (result && result.reason === "pair_used") return errorResponse("pair_used");
  if (result && result.reason === "too_many_mobile_tokens") {
    return errorResponse("too_many_mobile_tokens");
  }
  if (result && result.reason === "pair_invalid") return errorResponse("pair_invalid");
  return errorResponse("storage_error");
}

async function handleMobileTokensList(request, env, mobileAuth) {
  const gate = await requireQkAuth(request, env, mobileAuth);
  if (gate.error) return errorResponse(gate.error);
  const result = await callAccount(env, "/mobile/tokens/list", {});
  if (!result || result.ok !== true) return errorResponse("storage_error");
  return jsonResponse(200, { tokens: result.tokens });
}

async function handleMobileTokenDelete(request, env, options, mobileAuth, tokenId) {
  const gate = await requireQkAuth(request, env, mobileAuth);
  if (gate.error) return errorResponse(gate.error);
  if (!isMobileTokenIdFormat(tokenId)) return errorResponse("token_not_found");
  const result = await callAccount(env, "/mobile/tokens/revoke", {
    tokenId,
    nowMs: currentNow(options),
  });
  if (result && result.ok === true) {
    return jsonResponse(200, {
      ok: true,
      token_id: result.tokenId,
      revoked: true,
      revoked_at_ms: result.revokedAtMs,
    });
  }
  if (result && result.reason === "token_not_found") return errorResponse("token_not_found");
  return errorResponse("storage_error");
}

export async function handleRequest(request, env, ctx = {}, options = {}) {
  try {
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    // qm_ 手机只读凭据：先认证/吊销（401），再默认拒绝白名单（403）。
    const token = parseBearerToken(request.headers.get("authorization"));
    let mobileAuth = null;
    if (isMobileToken(token)) {
      const checked = await authenticateMobileToken(token, env, currentNow(options));
      if (!checked.auth) return errorResponse(checked.error);
      mobileAuth = checked.auth;
      if (!isMobileReadonlyAllowed(method, path, OBJECT_ROUTE_RE)) {
        return errorResponse("forbidden_readonly");
      }
    }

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
    if (path === "/v1/mobile/pair") {
      if (method !== "POST") return errorResponse("method_not_allowed");
      return await handleMobilePair(request, env, options);
    }
    if (path === "/v1/pairing-codes") {
      if (method !== "POST") return errorResponse("method_not_allowed");
      return await handlePairingCodes(request, env, options, mobileAuth);
    }
    if (path === "/v1/head") {
      if (method === "GET") return await handleHeadGet(request, env, mobileAuth);
      if (method === "PUT") return await handleHeadPut(request, env, options, mobileAuth);
      return errorResponse("method_not_allowed");
    }
    if (path === "/v1/library") {
      if (method !== "GET") return errorResponse("method_not_allowed");
      return await handleLibraryGet(request, env, mobileAuth);
    }
    if (path === "/v1/catalog") {
      if (method === "GET") return await handleCatalogGet(request, env, mobileAuth);
      if (method === "PUT") return await handleCatalogPut(request, env, options, mobileAuth);
      return errorResponse("method_not_allowed");
    }
    if (path === "/v1/mobile/tokens") {
      if (method !== "GET") return errorResponse("method_not_allowed");
      return await handleMobileTokensList(request, env, mobileAuth);
    }
    const mobileTokenMatch = MOBILE_TOKEN_ROUTE_RE.exec(path);
    if (mobileTokenMatch) {
      if (method !== "DELETE") return errorResponse("method_not_allowed");
      return await handleMobileTokenDelete(request, env, options, mobileAuth, mobileTokenMatch[1]);
    }
    if (path === "/v1/objects" || path.startsWith("/v1/objects/")) {
      return await handleObjectRoute(request, env, path, method, options, mobileAuth);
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
