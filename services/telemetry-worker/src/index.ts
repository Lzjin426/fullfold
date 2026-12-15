// Fullfold 单 Worker 入口：
//   POST /v1/telemetry  匿名每日计数（白名单字段、无 IP、主键幂等 MAX 聚合）
//   GET  /v1/latest.json GitHub Releases 边缘缓存中转 + D1 共享缓存 + 独立更新检查聚合计数
//   PUT  /v1/latest.json Bearer Token 保护的手动写入最新版清单（清 Edge Cache）
//   GET  /v1/stats       Bearer Token 保护的只读聚合统计
//
// 隐私红线：不读取、不记录、不存储用户 IP；不调用 console.log 打印请求内容。

import {
  ALLOWED_ARCH,
  ALLOWED_OS,
  CACHE_TTL_SECONDS,
  GITHUB_RELEASE_URL,
  MAX_BODY_BYTES,
  RELEASE_FIELDS,
  RELAY_USER_AGENT,
} from "./constants.ts";
import { buildStats, formatDay } from "./stats.ts";
import type {
  CacheLike,
  D1Database,
  Env,
  ExecutionContext,
  Runtime,
} from "./types.ts";
import {
  isValidArch,
  isValidOs,
  isValidVersion,
  validateTelemetry,
} from "./validate.ts";

const TELEMETRY_UPSERT = `INSERT INTO daily_usage (
  day, install_id, version, os, arch, locale,
  app_open, clip_save, image_save, export_quiet, export_obsidian,
  external_vault_open, search_open, updated_at
) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(day, install_id) DO UPDATE SET
  version = excluded.version,
  os = excluded.os,
  arch = excluded.arch,
  locale = excluded.locale,
  app_open = MAX(daily_usage.app_open, excluded.app_open),
  clip_save = MAX(daily_usage.clip_save, excluded.clip_save),
  image_save = MAX(daily_usage.image_save, excluded.image_save),
  export_quiet = MAX(daily_usage.export_quiet, excluded.export_quiet),
  export_obsidian = MAX(daily_usage.export_obsidian, excluded.export_obsidian),
  external_vault_open = MAX(daily_usage.external_vault_open, excluded.external_vault_open),
  search_open = MAX(daily_usage.search_open, excluded.search_open),
  updated_at = excluded.updated_at`;

const UPDATE_CHECK_UPSERT = `INSERT INTO daily_update_checks (
  day, version, os, arch, check_count, updated_at
) VALUES (?, ?, ?, ?, 1, ?)
ON CONFLICT(day, version, os, arch) DO UPDATE SET
  check_count = daily_update_checks.check_count + 1,
  updated_at = excluded.updated_at`;

const RELEASE_CACHE_SELECT =
  "SELECT payload_json, fetched_at FROM latest_release_cache WHERE id = 1";

const RELEASE_CACHE_UPSERT = `INSERT INTO latest_release_cache (id, payload_json, fetched_at)
VALUES (1, ?, ?)
ON CONFLICT(id) DO UPDATE SET
  payload_json = excluded.payload_json,
  fetched_at = excluded.fetched_at`;

function defaultRuntime(): Runtime {
  const globalCaches = (globalThis as unknown as {
    caches?: { default?: CacheLike };
  }).caches;
  return {
    fetchImpl: (input, init) => fetch(input, init as RequestInit),
    cache: globalCaches?.default,
    now: () => new Date(),
  };
}

function jsonResponse(
  status: number,
  body: unknown,
  extraHeaders: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      ...extraHeaders,
    },
  });
}

function errorResponse(status: number, error: string, extraHeaders: Record<string, string> = {}): Response {
  return jsonResponse(status, { ok: false, error }, extraHeaders);
}

function safeTokenEqual(left: string, right: string): boolean {
  const encoder = new TextEncoder();
  const a = encoder.encode(left);
  const b = encoder.encode(right);
  const length = Math.max(a.length, b.length);
  let diff = a.length ^ b.length;
  for (let i = 0; i < length; i += 1) {
    diff |= (a[i] ?? 0) ^ (b[i] ?? 0);
  }
  return diff === 0;
}

async function handleTelemetry(
  request: Request,
  env: Env,
  runtime: Runtime,
): Promise<Response> {
  let text: string;
  try {
    text = await request.text();
  } catch {
    return errorResponse(400, "invalid_body");
  }
  const byteLength = new TextEncoder().encode(text).length;
  if (byteLength > MAX_BODY_BYTES) {
    return errorResponse(413, "payload_too_large");
  }
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return errorResponse(400, "invalid_json");
  }
  const checked = validateTelemetry(raw);
  if (!checked.ok) {
    return errorResponse(400, checked.error);
  }
  const p = checked.value;
  const updatedAt = runtime.now().toISOString();
  try {
    await env.DB.prepare(TELEMETRY_UPSERT)
      .bind(
        p.day,
        p.install_id,
        p.version,
        p.os,
        p.arch,
        p.locale,
        p.counts.app_open,
        p.counts.clip_save,
        p.counts.image_save,
        p.counts.export_quiet,
        p.counts.export_obsidian,
        p.counts.external_vault_open,
        p.counts.search_open,
        updatedAt,
      )
      .run();
  } catch {
    return errorResponse(500, "storage_error");
  }
  return jsonResponse(200, { ok: true });
}

function sanitizeUpdateCheckHeaders(request: Request, runtime: Runtime) {
  const version = request.headers.get("X-Fullfold-Version");
  const os = request.headers.get("X-Fullfold-OS");
  const arch = request.headers.get("X-Fullfold-Arch");
  return {
    day: formatDay(runtime.now()),
    version: isValidVersion(version) ? version : "unknown",
    os: isValidOs(os) ? os : "unknown",
    arch: isValidArch(arch) ? arch : "unknown",
    updatedAt: runtime.now().toISOString(),
  };
}

function queueUpdateCheck(
  env: Env,
  request: Request,
  ctx: ExecutionContext,
  runtime: Runtime,
): void {
  try {
    const fields = sanitizeUpdateCheckHeaders(request, runtime);
    const promise = Promise.resolve(
      env.DB.prepare(UPDATE_CHECK_UPSERT).bind(
        fields.day,
        fields.version,
        fields.os,
        fields.arch,
        fields.updatedAt,
      ).run(),
    ).catch(() => undefined);
    ctx.waitUntil(promise);
  } catch {
    // 聚合计数失败绝不影响更新中转本身。
  }
}

function extractReleasePayload(body: unknown): Record<string, unknown> | null {
  if (typeof body !== "object" || body === null || Array.isArray(body)) return null;
  const source = body as Record<string, unknown>;
  if (
    typeof source.tag_name !== "string" ||
    !source.tag_name ||
    !Array.isArray(source.assets)
  ) {
    return null;
  }
  const payload: Record<string, unknown> = {};
  for (const field of RELEASE_FIELDS) {
    const value = source[field];
    payload[field] =
      field === "assets" ? value : typeof value === "string" ? value : null;
  }
  return payload;
}

interface CachedRelease {
  payloadJson: string;
  fetchedAtMs: number;
}

async function readCachedRelease(env: Env): Promise<CachedRelease | null> {
  try {
    const row = await env.DB.prepare(RELEASE_CACHE_SELECT).first<{
      payload_json?: unknown;
      fetched_at?: unknown;
    }>();
    if (
      !row ||
      typeof row.payload_json !== "string" ||
      typeof row.fetched_at !== "string"
    ) {
      return null;
    }
    const fetchedAtMs = Date.parse(row.fetched_at);
    if (!Number.isFinite(fetchedAtMs)) return null;
    return { payloadJson: row.payload_json, fetchedAtMs };
  } catch {
    return null;
  }
}

function releaseResponse(
  payloadJson: string,
  cacheTag: string,
  cacheable = true,
): Response {
  return new Response(payloadJson, {
    status: 200,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": cacheable
        ? `public, max-age=${CACHE_TTL_SECONDS}, s-maxage=${CACHE_TTL_SECONDS}`
        : "no-store",
      "X-Fullfold-Cache": cacheTag,
    },
  });
}

function cacheAtEdge(
  cacheKey: Request,
  response: Response,
  ctx: ExecutionContext,
  runtime: Runtime,
): void {
  if (!runtime.cache) return;
  try {
    const toCache = response.clone();
    ctx.waitUntil(
      Promise.resolve(runtime.cache.put(cacheKey, toCache)).catch(() => undefined),
    );
  } catch {
    // 缓存写失败不影响本次返回。
  }
}

async function handleLatest(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  runtime: Runtime,
): Promise<Response> {
  const cacheKey = new Request(
    new URL("/v1/latest.json", request.url).toString(),
    { method: "GET" },
  );
  let cached: Response | undefined;
  if (runtime.cache) {
    try {
      cached = await runtime.cache.match(cacheKey);
    } catch {
      cached = undefined;
    }
  }
  if (cached) {
    const headers = new Headers(cached.headers);
    headers.set("X-Fullfold-Cache", "HIT");
    queueUpdateCheck(env, request, ctx, runtime);
    return new Response(cached.body, {
      status: cached.status,
      statusText: cached.statusText,
      headers,
    });
  }

  const now = runtime.now();
  const stored = await readCachedRelease(env);
  if (
    stored &&
    now.getTime() - stored.fetchedAtMs <= CACHE_TTL_SECONDS * 1000
  ) {
    queueUpdateCheck(env, request, ctx, runtime);
    const response = releaseResponse(stored.payloadJson, "D1-HIT");
    cacheAtEdge(cacheKey, response, ctx, runtime);
    return response;
  }

  let failure = "upstream_error";
  let payloadJson: string | null = null;
  try {
    const headers: Record<string, string> = {
      "User-Agent": RELAY_USER_AGENT,
      Accept: "application/vnd.github+json",
    };
    const githubToken = (env.GITHUB_TOKEN ?? "").trim();
    if (githubToken) headers.Authorization = `Bearer ${githubToken}`;
    const upstream = await runtime.fetchImpl(GITHUB_RELEASE_URL, {
      method: "GET",
      headers,
    });
    if (!upstream.ok) {
      failure = "upstream_error";
    } else {
      let body: unknown;
      try {
        body = await upstream.json();
      } catch {
        failure = "upstream_invalid_json";
        body = undefined;
      }
      if (failure === "upstream_error") {
        const payload = extractReleasePayload(body);
        if (payload) payloadJson = JSON.stringify(payload);
        else failure = "upstream_invalid_release";
      }
    }
  } catch {
    failure = "upstream_unreachable";
  }

  if (payloadJson !== null) {
    try {
      await env.DB.prepare(RELEASE_CACHE_UPSERT)
        .bind(payloadJson, now.toISOString())
        .run();
    } catch {
      // D1 写失败不影响本次上游结果返回。
    }
    queueUpdateCheck(env, request, ctx, runtime);
    const response = releaseResponse(payloadJson, "MISS");
    cacheAtEdge(cacheKey, response, ctx, runtime);
    return response;
  }

  if (stored) {
    queueUpdateCheck(env, request, ctx, runtime);
    return releaseResponse(stored.payloadJson, "STALE", false);
  }
  return errorResponse(502, failure);
}

function authorizeBearer(request: Request, env: Env): Response | null {
  const expected = (env.STATS_READ_TOKEN ?? "").trim();
  if (!expected) {
    return errorResponse(503, "stats_token_not_configured");
  }
  const header = request.headers.get("Authorization") ?? "";
  const match = /^Bearer\s+(.+)$/i.exec(header.trim());
  if (!match || !safeTokenEqual(match[1], expected)) {
    return errorResponse(401, "unauthorized", { "WWW-Authenticate": "Bearer" });
  }
  return null;
}

async function handlePutLatest(
  request: Request,
  env: Env,
  runtime: Runtime,
): Promise<Response> {
  const denied = authorizeBearer(request, env);
  if (denied) return denied;
  let text: string;
  try {
    text = await request.text();
  } catch {
    return errorResponse(400, "invalid_body");
  }
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return errorResponse(400, "invalid_json");
  }
  const payload = extractReleasePayload(raw);
  if (!payload) {
    return errorResponse(400, "invalid_release");
  }
  const payloadJson = JSON.stringify(payload);
  const fetchedAt = runtime.now().toISOString();
  try {
    await env.DB.prepare(RELEASE_CACHE_UPSERT).bind(payloadJson, fetchedAt).run();
  } catch {
    return errorResponse(500, "storage_error");
  }
  const cacheKey = new Request(
    new URL("/v1/latest.json", request.url).toString(),
    { method: "GET" },
  );
  if (runtime.cache) {
    try {
      if (runtime.cache.delete) {
        await runtime.cache.delete(cacheKey);
      } else {
        await runtime.cache.put(
          cacheKey,
          releaseResponse(payloadJson, "MISS"),
        );
      }
    } catch {
      // 清缓存失败不影响已写入 D1 的结果。
    }
  }
  return jsonResponse(200, { ok: true });
}

async function handleStats(
  request: Request,
  env: Env,
  runtime: Runtime,
): Promise<Response> {
  const denied = authorizeBearer(request, env);
  if (denied) return denied;
  try {
    const stats = await buildStats(env.DB as D1Database, runtime);
    return jsonResponse(200, stats, { "cache-control": "no-store" });
  } catch {
    return errorResponse(500, "stats_error");
  }
}

export async function handleRequest(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  runtime: Runtime = defaultRuntime(),
): Promise<Response> {
  const url = new URL(request.url);
  if (url.pathname === "/v1/telemetry") {
    if (request.method !== "POST") {
      return errorResponse(405, "method_not_allowed", { Allow: "POST" });
    }
    return handleTelemetry(request, env, runtime);
  }
  if (url.pathname === "/v1/latest.json") {
    if (request.method === "GET") {
      return handleLatest(request, env, ctx, runtime);
    }
    if (request.method === "PUT") {
      return handlePutLatest(request, env, runtime);
    }
    return errorResponse(405, "method_not_allowed", { Allow: "GET, PUT" });
  }
  if (url.pathname === "/v1/stats") {
    if (request.method !== "GET") {
      return errorResponse(405, "method_not_allowed", { Allow: "GET" });
    }
    return handleStats(request, env, runtime);
  }
  return errorResponse(404, "not_found");
}

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return handleRequest(request, env, ctx);
  },
};
