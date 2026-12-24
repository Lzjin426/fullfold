// 离线自动化测试：零外部依赖，使用 Node 24 内置 node:sqlite 执行真实 schema.sql，
// 不访问真实 Cloudflare / GitHub 网络。

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

import { handleRequest } from "../src/index.ts";
import type {
  CacheLike,
  D1Database,
  D1PreparedStatement,
  D1Result,
  Env,
  ExecutionContext,
  Runtime,
} from "../src/types.ts";

const SCHEMA_SQL = readFileSync(new URL("../schema.sql", import.meta.url), "utf8");
const TODAY = new Date("2026-12-15T08:00:00.000Z");

interface DbQuery {
  sql: string;
  params: unknown[];
}

class FakeStatement implements D1PreparedStatement {
  db: FakeD1;
  sql: string;
  params: unknown[];

  constructor(db: FakeD1, sql: string, params: unknown[] = []) {
    this.db = db;
    this.sql = sql;
    this.params = params;
  }

  bind(...values: unknown[]): D1PreparedStatement {
    return new FakeStatement(this.db, this.sql, values);
  }

  record(): void {
    this.db.queries.push({ sql: this.sql, params: [...this.params] });
  }

  async first<T = Record<string, unknown>>(column?: string): Promise<T | null> {
    this.record();
    const row = this.db.raw.prepare(this.sql).get(...(this.params as never[])) as
      | Record<string, unknown>
      | undefined;
    if (!row) return null;
    if (column) return (row[column] as T) ?? null;
    return row as T;
  }

  async all<T = Record<string, unknown>>(): Promise<D1Result<T>> {
    this.record();
    const rows = this.db.raw.prepare(this.sql).all(...(this.params as never[])) as T[];
    return { results: rows, success: true };
  }

  async run(): Promise<D1Result> {
    this.record();
    const info = this.db.raw.prepare(this.sql).run(...(this.params as never[]));
    return { success: true, meta: { changes: Number(info.changes) } };
  }
}

class FakeD1 implements D1Database {
  raw: DatabaseSync;
  queries: DbQuery[] = [];

  constructor() {
    this.raw = new DatabaseSync(":memory:");
    this.raw.exec(SCHEMA_SQL);
  }

  prepare(sql: string): D1PreparedStatement {
    return new FakeStatement(this, sql);
  }

  rows(sql: string, ...params: unknown[]): Record<string, unknown>[] {
    return this.raw.prepare(sql).all(...(params as never[])) as Record<string, unknown>[];
  }
}

class FakeCache implements CacheLike {
  entries = new Map<string, Response>();
  puts = 0;

  key(request: Request | string): string {
    return typeof request === "string" ? request : request.url;
  }

  async match(request: Request | string): Promise<Response | undefined> {
    const hit = this.entries.get(this.key(request));
    return hit ? hit.clone() : undefined;
  }

  async put(request: Request | string, response: Response): Promise<void> {
    this.puts += 1;
    this.entries.set(this.key(request), response.clone());
  }

  async delete(request: Request | string): Promise<boolean> {
    return this.entries.delete(this.key(request));
  }
}

class FakeCtx implements ExecutionContext {
  tasks: Promise<unknown>[] = [];

  waitUntil(promise: Promise<unknown>): void {
    this.tasks.push(promise);
  }

  async flush(): Promise<void> {
    while (this.tasks.length > 0) {
      const pending = this.tasks.splice(0);
      await Promise.allSettled(pending);
    }
  }
}

interface UpstreamCall {
  url: string;
  init?: Record<string, unknown>;
}

function makeRuntime(options: {
  upstream?: (url: string, init?: Record<string, unknown>) => Promise<Response>;
  cache?: FakeCache;
  now?: Date;
} = {}): { runtime: Runtime; calls: UpstreamCall[] } {
  const calls: UpstreamCall[] = [];
  const cache = options.cache ?? new FakeCache();
  const runtime: Runtime = {
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      if (options.upstream) return options.upstream(url, init);
      throw new Error("unexpected upstream call");
    },
    cache,
    now: () => options.now ?? TODAY,
  };
  return { runtime, calls };
}

function validPayload(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    day: "2026-12-15",
    install_id: "11111111-1111-4111-8111-111111111111",
    version: "0.1.1",
    os: "windows",
    arch: "x86_64",
    locale: "zh-CN",
    counts: { app_open: 1 },
    ...overrides,
  };
}

async function postTelemetry(
  env: Env,
  runtime: Runtime,
  payload: unknown,
  headers: Record<string, string> = {},
): Promise<Response> {
  const ctx = new FakeCtx();
  const request = new Request("https://api.fullfold.xyz/v1/telemetry", {
    method: "POST",
    headers: { "content-type": "application/json", ...headers },
    body: typeof payload === "string" ? payload : JSON.stringify(payload),
  });
  const response = await handleRequest(request, env, ctx, runtime);
  await ctx.flush();
  return response;
}

async function getLatest(
  env: Env,
  runtime: Runtime,
  init: RequestInit = {},
): Promise<Response> {
  const ctx = new FakeCtx();
  const response = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", init),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();
  return response;
}

function releaseJson(overrides: Record<string, unknown> = {}): string {
  return JSON.stringify({
    url: "https://api.github.com/repos/Lzjin426/fullfold/releases/1",
    id: 123,
    tag_name: "v0.2.0",
    name: "Fullfold v0.2.0",
    html_url: "https://github.com/Lzjin426/fullfold/releases/tag/v0.2.0",
    body: "Release notes",
    published_at: "2026-12-01T00:00:00Z",
    author: { login: "alice" },
    assets: [
      {
        name: "Fullfold-v0.2.0-windows-x64-setup.exe",
        browser_download_url: "https://example.invalid/setup.exe",
        size: 42,
      },
      {
        name: "SHA256SUMS.txt",
        browser_download_url: "https://example.invalid/SHA256SUMS.txt",
        size: 12,
      },
    ],
    ...overrides,
  });
}

test("telemetry upsert is idempotent with MAX merge and separate days", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db };
  const { runtime } = makeRuntime();

  const first = await postTelemetry(env, runtime, validPayload({
    counts: { app_open: 2, clip_save: 1, search_open: 5 },
  }));
  assert.equal(first.status, 200);
  assert.deepEqual(await first.json(), { ok: true });

  // 重复上报：更低的 app_open 不能覆盖，更高的 clip_save 取最大值，缺失字段按 0 不下降。
  const second = await postTelemetry(env, runtime, validPayload({
    counts: { app_open: 1, clip_save: 4, export_quiet: 2 },
  }));
  assert.equal(second.status, 200);
  const rows = db.rows("SELECT * FROM daily_usage WHERE day = ?", "2026-12-15");
  assert.equal(rows.length, 1);
  const row = rows[0];
  assert.equal(Number(row.app_open), 2);
  assert.equal(Number(row.clip_save), 4);
  assert.equal(Number(row.search_open), 5);
  assert.equal(Number(row.export_quiet), 2);
  assert.equal(Number(row.image_save), 0);
  assert.equal(row.install_id, "11111111-1111-4111-8111-111111111111");

  // 同一天不同 install_id 与同一 install_id 不同日期都是独立行。
  await postTelemetry(env, runtime, validPayload({
    install_id: "22222222-2222-4222-9222-222222222222",
    counts: { app_open: 1 },
  }));
  await postTelemetry(env, runtime, validPayload({
    day: "2026-12-16",
    counts: { app_open: 1 },
  }));
  const all = db.rows("SELECT day, install_id FROM daily_usage ORDER BY day, install_id");
  assert.equal(all.length, 3);
});

test("telemetry validation rejects malformed, oversized and free-text payloads", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db };
  const { runtime } = makeRuntime();

  const cases: Array<[unknown, string]> = [
    ["not json", "invalid_json"],
    [[], "body_must_be_object"],
    [validPayload({ title: "private page title" }), "unknown_field:title"],
    [validPayload({ url: "https://example.com/page" }), "unknown_field:url"],
    [validPayload({ counts: { app_open: 1, title: "hello" } }), "unknown_counter:title"],
    [validPayload({ counts: { app_open: -1 } }), "invalid_counter:app_open"],
    [validPayload({ counts: { app_open: 1.5 } }), "invalid_counter:app_open"],
    [validPayload({ counts: { app_open: "3" } }), "invalid_counter:app_open"],
    [validPayload({ counts: { app_open: 1_000_001 } }), "invalid_counter:app_open"],
    [validPayload({ counts: "app_open=1" }), "invalid_counts"],
    [validPayload({ day: "2026-02-30" }), "invalid_day"],
    [validPayload({ day: "2026-12-15T00:00:00Z" }), "invalid_day"],
    [validPayload({ day: "today" }), "invalid_day"],
    [validPayload({ install_id: "11111111-1111-1111-8111-111111111111" }), "invalid_install_id"],
    [validPayload({ install_id: "not-a-uuid" }), "invalid_install_id"],
    [validPayload({ os: "android" }), "invalid_os"],
    [validPayload({ arch: "amd64" }), "invalid_arch"],
    [validPayload({ locale: "https://example.com" }), "invalid_locale"],
    [validPayload({ locale: "not a locale" }), "invalid_locale"],
    [validPayload({ version: "../../etc/passwd" }), "invalid_version"],
    [validPayload({ version: "1.0.0 with spaces" }), "invalid_version"],
    [validPayload({ version: "1".repeat(40) }), "invalid_version"],
    [validPayload({ counts: { app_open: 1, extra: 2 } }), "unknown_counter:extra"],
  ];

  for (const [payload, expectedError] of cases) {
    const response = await postTelemetry(env, runtime, payload);
    assert.equal(response.status, 400, `payload ${JSON.stringify(payload)}`);
    const body = await response.json() as { error: string };
    assert.equal(body.error, expectedError);
  }

  // 超长正文（> 4096 字节）直接 413，即使里面是合法字段也不解析。
  const huge = await postTelemetry(env, runtime, validPayload({ pad: "x".repeat(5000) }));
  assert.equal(huge.status, 413);
  assert.equal(db.queries.length, 0, "非法请求不能触碰数据库");
});

test("telemetry never reads/stores/logs IP addresses anywhere", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db, STATS_READ_TOKEN: "unit-test-read-token" };
  const { runtime } = makeRuntime({
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  const ip = "203.0.113.45";
  const headers = {
    "CF-Connecting-IP": ip,
    "X-Forwarded-For": ip,
    "True-Client-IP": ip,
  };
  const response = await postTelemetry(env, runtime, validPayload(), headers);
  assert.equal(response.status, 200);
  const text = await response.text();
  assert.ok(!text.includes(ip));

  // 更新中转与统计接口同样带着 IP 请求头，任何 SQL / 绑定参数都不能出现它。
  const ctx = new FakeCtx();
  const latest = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", { headers }),
    env,
    ctx,
    runtime,
  );
  assert.equal(latest.status, 200);
  await ctx.flush();
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/stats", {
      headers: { ...headers, Authorization: "Bearer unit-test-read-token" },
    }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();

  const serializedQueries = JSON.stringify(db.queries);
  assert.ok(!serializedQueries.includes(ip), "SQL 与参数中出现了 IP");
  assert.ok(!serializedQueries.includes("CF-Connecting"), "Worker 不应读取 IP 请求头");
  for (const table of ["daily_usage", "daily_update_checks"]) {
    const columns = db.rows(`PRAGMA table_info(${table})`).map((c) => String(c.name).toLowerCase());
    assert.ok(!columns.some((name) => name === "ip" || name.includes("address")), `${table} 含 IP 列`);
    const rows = db.rows(`SELECT * FROM ${table}`);
    assert.ok(!JSON.stringify(rows).includes(ip));
  }
});

test("latest relay caches GitHub release, filters fields and aggregates update checks", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db };
  const cache = new FakeCache();
  const { runtime, calls } = makeRuntime({
    cache,
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  const ctx = new FakeCtx();
  const requestHeaders = {
    "X-Fullfold-Version": "0.1.1",
    "X-Fullfold-OS": "windows",
    "X-Fullfold-Arch": "x86_64",
  };

  const miss = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", { headers: requestHeaders }),
    env,
    ctx,
    runtime,
  );
  assert.equal(miss.status, 200);
  assert.equal(miss.headers.get("X-Fullfold-Cache"), "MISS");
  const maxAge = Number(/max-age=(\d+)/.exec(miss.headers.get("cache-control") ?? "")?.[1]);
  assert.ok(maxAge >= 300 && maxAge <= 600, `TTL 应在 5–10 分钟：${maxAge}`);
  const payload = await miss.json() as Record<string, unknown>;
  assert.deepEqual(Object.keys(payload).sort(), [
    "assets",
    "body",
    "html_url",
    "published_at",
    "tag_name",
  ]);
  assert.equal(payload.tag_name, "v0.2.0");
  assert.equal(payload.html_url, "https://github.com/Lzjin426/fullfold/releases/tag/v0.2.0");
  assert.equal(payload.body, "Release notes");
  assert.equal(payload.published_at, "2026-12-01T00:00:00Z");
  assert.equal((payload.assets as unknown[]).length, 2);

  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "https://api.github.com/repos/Lzjin426/fullfold/releases/latest");
  const upstreamHeaders = calls[0].init?.headers as Record<string, string>;
  assert.equal(upstreamHeaders["User-Agent"], "Fullfold-Update-Relay");
  assert.equal(cache.puts, 1);
  await ctx.flush();

  let checkRows = db.rows("SELECT * FROM daily_update_checks ORDER BY version");
  assert.equal(checkRows.length, 1);
  assert.equal(checkRows[0].day, "2026-12-15");
  assert.equal(checkRows[0].version, "0.1.1");
  assert.equal(checkRows[0].os, "windows");
  assert.equal(checkRows[0].arch, "x86_64");
  assert.equal(Number(checkRows[0].check_count), 1);

  // 第二次命中边缘缓存：不访问 GitHub，但更新检查聚合继续累加（不同请求头各记一行）。
  const hit = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", {
      headers: { ...requestHeaders, "X-Fullfold-Version": "0.1.2" },
    }),
    env,
    ctx,
    runtime,
  );
  assert.equal(hit.status, 200);
  assert.equal(hit.headers.get("X-Fullfold-Cache"), "HIT");
  assert.equal(calls.length, 1, "缓存命中时不能再回源");
  assert.deepEqual(Object.keys(await hit.json() as object).sort(), [
    "assets",
    "body",
    "html_url",
    "published_at",
    "tag_name",
  ]);
  await ctx.flush();

  // 同版本/系统/架构再次请求则复用同一聚合行并 +1。
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", { headers: requestHeaders }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();
  checkRows = db.rows(
    "SELECT version, check_count FROM daily_update_checks ORDER BY version",
  );
  assert.equal(checkRows.length, 2);
  assert.deepEqual(
    checkRows.map((row) => [row.version, Number(row.check_count)]),
    [["0.1.1", 2], ["0.1.2", 1]],
  );
});

test("latest relay returns 502 on upstream HTTP error, bad JSON or invalid release", async () => {
  const scenarios: Array<[string, () => Promise<Response>]> = [
    ["http 500", async () => new Response("oops", { status: 500 })],
    ["bad json", async () => new Response("{not json", { status: 200 })],
    ["html body", async () => new Response("<html></html>", { status: 200 })],
    ["missing tag", async () => new Response(JSON.stringify({ assets: [] }), { status: 200 })],
    ["missing assets", async () => new Response(JSON.stringify({ tag_name: "v1.0.0" }), { status: 200 })],
    ["network error", async () => { throw new Error("connection reset"); }],
  ];

  for (const [name, upstream] of scenarios) {
    const db = new FakeD1();
    const env: Env = { DB: db };
    const cache = new FakeCache();
    const { runtime } = makeRuntime({ cache, upstream });
    const ctx = new FakeCtx();
    const response = await handleRequest(
      new Request("https://api.fullfold.xyz/v1/latest.json"),
      env,
      ctx,
      runtime,
    );
    assert.equal(response.status, 502, name);
    assert.equal(cache.puts, 0, `${name} 不得写入缓存`);
    await ctx.flush();
    assert.equal(db.rows("SELECT * FROM daily_update_checks").length, 0, `${name} 不应计入成功检查`);
  }
});

test("update check headers are sanitized and never store install ids or free text", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db };
  const cache = new FakeCache();
  const { runtime } = makeRuntime({
    cache,
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  const ctx = new FakeCtx();
  const headers = {
    "X-Fullfold-Version": "0.1.1 https://example.com/?title=secret",
    "X-Fullfold-OS": "linux",
    "X-Fullfold-Arch": "/home/alice/private",
    "X-Fullfold-Install-Id": "11111111-1111-4111-8111-111111111111",
  };
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", { headers }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", { headers }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();
  const rows = db.rows("SELECT * FROM daily_update_checks");
  assert.equal(rows.length, 1);
  assert.equal(rows[0].version, "unknown");
  assert.equal(rows[0].os, "linux");
  assert.equal(rows[0].arch, "unknown");
  assert.equal(Number(rows[0].check_count), 2);
  const columns = db.rows("PRAGMA table_info(daily_update_checks)").map((c) => String(c.name));
  assert.deepEqual(columns.sort(), [
    "arch",
    "check_count",
    "day",
    "os",
    "updated_at",
    "version",
  ]);
  const serialized = JSON.stringify(rows);
  assert.ok(!serialized.includes("example.com"));
  assert.ok(!serialized.includes("/home/alice"));
  assert.ok(!serialized.includes("11111111-1111-4111-8111-111111111111"));
});

test("stats endpoint requires Bearer STATS_READ_TOKEN and never leaks it", async () => {
  const db = new FakeD1();
  const { runtime } = makeRuntime();
  const token = "unit-test-read-token";
  const env: Env = { DB: db, STATS_READ_TOKEN: token };

  for (const headers of [
    {},
    { Authorization: "Bearer wrong-token" },
    { Authorization: "Basic dW5pdDp0ZXN0" },
    { Authorization: token },
  ]) {
    const response = await handleRequest(
      new Request("https://api.fullfold.xyz/v1/stats", { headers }),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, 401);
    assert.equal(response.headers.get("WWW-Authenticate"), "Bearer");
  }

  const missingSecret = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/stats", {
      headers: { Authorization: "Bearer anything" },
    }),
    { DB: db },
    new FakeCtx(),
    runtime,
  );
  assert.equal(missingSecret.status, 503);

  const ok = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/stats", {
      headers: { Authorization: `Bearer ${token}` },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(ok.status, 200);
  assert.equal(ok.headers.get("cache-control"), "no-store");
  const body = await ok.text();
  assert.ok(!body.includes(token));
});

test("stats endpoint reports DAU/WAU/MAU, retention, distributions and update checks", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db, STATS_READ_TOKEN: "unit-test-read-token" };
  const { runtime } = makeRuntime({
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  const idA = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const idB = "bbbbbbbb-bbbb-4bbb-9bbb-bbbbbbbbbbbb";
  const idC = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

  const reports: Array<[string, string, Record<string, unknown>, Record<string, string>]> = [
    ["2026-11-01", idA, { app_open: 1 }, { os: "windows", arch: "x86_64", version: "0.1.0", locale: "zh-CN" }],
    ["2026-11-02", idA, { app_open: 3 }, { os: "windows", arch: "x86_64", version: "0.1.0", locale: "zh-CN" }],
    ["2026-11-08", idA, { app_open: 1 }, { os: "windows", arch: "x86_64", version: "0.1.1", locale: "zh-CN" }],
    ["2026-12-01", idA, { app_open: 1 }, { os: "windows", arch: "x86_64", version: "0.1.1", locale: "zh-CN" }],
    ["2026-12-15", idA, { app_open: 2 }, { os: "windows", arch: "x86_64", version: "0.1.1", locale: "zh-CN" }],
    ["2026-11-01", idB, { app_open: 1 }, { os: "linux", arch: "x86_64", version: "0.1.0", locale: "en" }],
    ["2026-12-09", idB, { app_open: 1 }, { os: "linux", arch: "x86_64", version: "0.1.1", locale: "en" }],
    ["2026-12-15", idB, { app_open: 1, clip_save: 2, search_open: 5 }, { os: "linux", arch: "x86_64", version: "0.1.1", locale: "en" }],
    ["2026-12-14", idC, { app_open: 1, export_quiet: 4 }, { os: "windows", arch: "aarch64", version: "0.1.1", locale: "en" }],
    ["2026-12-15", idC, { app_open: 1, image_save: 1, export_quiet: 2, export_obsidian: 1, external_vault_open: 1, search_open: 3 }, { os: "windows", arch: "aarch64", version: "0.1.1", locale: "en" }],
  ];
  for (const [day, installId, counts, meta] of reports) {
    const response = await postTelemetry(env, runtime, validPayload({
      day,
      install_id: installId,
      ...meta,
      counts,
    }));
    assert.equal(response.status, 200, `${day} ${installId}`);
  }

  // 两次更新检查聚合（1 次 windows/0.1.1 + 1 次 linux/0.1.1）。
  const ctx = new FakeCtx();
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", {
      headers: { "X-Fullfold-Version": "0.1.1", "X-Fullfold-OS": "windows", "X-Fullfold-Arch": "x86_64" },
    }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();
  await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", {
      headers: { "X-Fullfold-Version": "0.1.1", "X-Fullfold-OS": "linux", "X-Fullfold-Arch": "x86_64" },
    }),
    env,
    ctx,
    runtime,
  );
  await ctx.flush();

  const response = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/stats", {
      headers: { Authorization: "Bearer unit-test-read-token" },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(response.status, 200);
  const stats = await response.json() as Record<string, any>;
  assert.equal(stats.day, "2026-12-15");
  assert.equal(stats.window_days, 30);
  assert.deepEqual(stats.active, { dau_today: 3, wau_7d: 3, mau_30d: 3 });
  assert.equal(stats.dau_30d.length, 30);
  assert.equal(stats.dau_30d[0].day, "2026-11-16");
  assert.equal(stats.dau_30d[0].dau, 0);
  assert.equal(stats.dau_30d[29].day, "2026-12-15");
  assert.equal(stats.dau_30d[29].dau, 3);

  assert.deepEqual(stats.retention.next_day, { eligible: 3, returned: 2, rate: 0.6667 });
  assert.deepEqual(stats.retention.day_7, { eligible: 2, returned: 1, rate: 0.5 });
  assert.deepEqual(stats.retention.day_30, { eligible: 2, returned: 1, rate: 0.5 });

  assert.deepEqual(stats.distributions.os, [
    { value: "windows", installs: 2 },
    { value: "linux", installs: 1 },
  ]);
  assert.deepEqual(stats.distributions.arch, [
    { value: "x86_64", installs: 2 },
    { value: "aarch64", installs: 1 },
  ]);

  assert.deepEqual(stats.feature_counts, {
    app_open: 7,
    clip_save: 2,
    image_save: 1,
    export_quiet: 6,
    export_obsidian: 1,
    external_vault_open: 1,
    search_open: 8,
  });
  assert.equal(stats.update_checks.total, 2);
  assert.deepEqual(stats.update_checks.by_version, [{ value: "0.1.1", checks: 2 }]);
  assert.equal(stats.update_checks.daily_30d.length, 1);
  assert.equal(stats.update_checks.daily_30d[0].checks, 2);

  const serialized = JSON.stringify(stats);
  for (const id of [idA, idB, idC]) {
    assert.ok(!serialized.includes(id), "统计接口绝不能返回 install_id");
  }
});

test("latest relay returns fresh D1 cache without calling GitHub", async () => {
  const db = new FakeD1();
  const payload = JSON.stringify({ tag_name: "v0.2.0", html_url: "h", body: "b", published_at: "p", assets: [] });
  const fetchedAt = new Date(TODAY.getTime() - 60_000).toISOString();
  db.raw.prepare("INSERT INTO latest_release_cache (id, payload_json, fetched_at) VALUES (1, ?, ?)")
    .run(payload, fetchedAt);
  const cache = new FakeCache();
  const { runtime, calls } = makeRuntime({ cache });
  const response = await getLatest({ DB: db }, runtime);
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("X-Fullfold-Cache"), "D1-HIT");
  assert.equal((await response.json() as any).tag_name, "v0.2.0");
  assert.equal(calls.length, 0, "D1 新鲜命中不得回源 GitHub");
  assert.equal(cache.puts, 1);
});

test("latest relay serves stale D1 cache on GitHub 403 or network failure", async () => {
  const scenarios: Array<() => Promise<Response>> = [
    async () => new Response("rate limited", { status: 403 }),
    async () => { throw new Error("network down"); },
  ];
  for (const upstream of scenarios) {
    const db = new FakeD1();
    const payload = JSON.stringify({ tag_name: "v0.1.9", html_url: null, body: null, published_at: null, assets: [] });
    const fetchedAt = new Date(TODAY.getTime() - 3_600_000).toISOString();
    db.raw.prepare("INSERT INTO latest_release_cache (id, payload_json, fetched_at) VALUES (1, ?, ?)")
      .run(payload, fetchedAt);
    const cache = new FakeCache();
    const { runtime, calls } = makeRuntime({ cache, upstream });
    const response = await getLatest({ DB: db }, runtime);
    assert.equal(response.status, 200);
    assert.equal(response.headers.get("X-Fullfold-Cache"), "STALE");
    assert.equal((await response.json() as any).tag_name, "v0.1.9");
    // 1 次 API 回退 + 1 次网页回退（/releases/latest 同样失败）
    assert.equal(calls.length, 2);
    assert.equal(cache.puts, 0);
  }
});

test("PUT /v1/latest.json requires token and updates D1 cache for immediate GET", async () => {
  const db = new FakeD1();
  const token = "unit-test-read-token";
  const env: Env = { DB: db, STATS_READ_TOKEN: token };
  const cache = new FakeCache();
  const { runtime, calls } = makeRuntime({
    cache,
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  assert.equal((await getLatest(env, runtime)).status, 200);
  assert.equal(cache.entries.size, 1);
  const put = (body: string, headers: Record<string, string> = {}) =>
    handleRequest(
      new Request("https://api.fullfold.xyz/v1/latest.json", { method: "PUT", headers, body }),
      env,
      new FakeCtx(),
      runtime,
    );
  const denied = await put(releaseJson({ tag_name: "v0.3.0" }));
  assert.equal(denied.status, 401);
  assert.equal(denied.headers.get("WWW-Authenticate"), "Bearer");
  assert.equal((await put(releaseJson({ tag_name: "v0.3.0" }), { Authorization: "Bearer nope" })).status, 401);
  assert.equal((await put("{bad", { Authorization: `Bearer ${token}` })).status, 400);
  assert.equal((await put(JSON.stringify({ assets: [] }), { Authorization: `Bearer ${token}` })).status, 400);
  const written = await put(releaseJson({ tag_name: "v0.3.0" }), { Authorization: `Bearer ${token}` });
  assert.equal(written.status, 200);
  assert.equal(cache.entries.size, 0, "PUT 必须清掉 Edge Cache");
  const after = await getLatest(env, runtime);
  assert.equal(after.status, 200);
  assert.equal(after.headers.get("X-Fullfold-Cache"), "D1-HIT");
  assert.equal((await after.json() as any).tag_name, "v0.3.0");
  assert.equal(calls.length, 1, "PUT 写入后不应再回源 GitHub");
});

test("latest relay forwards GITHUB_TOKEN as Authorization header when configured", async () => {
  const { runtime, calls } = makeRuntime({
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  await getLatest({ DB: new FakeD1(), GITHUB_TOKEN: "ghp_unit_test" }, runtime);
  const headers = calls[0].init?.headers as Record<string, string>;
  assert.equal(headers.Authorization, "Bearer ghp_unit_test");
  const second = makeRuntime({
    upstream: async () => new Response(releaseJson(), { status: 200 }),
  });
  await getLatest({ DB: new FakeD1(), GITHUB_TOKEN: "   " }, second.runtime);
  assert.equal("Authorization" in (second.calls[0].init?.headers as object), false);
});

function webAssetsHtml(tag: string, names: string[], extra = ""): string {
  const rows = names
    .map(
      (name) =>
        `<li><a href="/Lzjin426/fullfold/releases/download/${tag}/${name}" rel="nofollow">${name}</a></li>`,
    )
    .join("\n");
  return `<div class="Box">${rows}${extra}</div>`;
}

const WEB_ASSETS = [
  "fullfold-extension-chromium-v0.1.9.zip",
  "Fullfold-v0.1.9-linux-x86_64.tar.gz",
  "Fullfold-v0.1.9-macos-arm64.dmg",
  "Fullfold-v0.1.9-macos-x86_64.dmg",
  "Fullfold-v0.1.9-windows-x64-setup.exe",
  "Fullfold-v0.1.9-windows-x64.zip",
  "SHA256SUMS.txt",
];

test("latest relay falls back to token-free GitHub web pages when API fails", async () => {
  const db = new FakeD1();
  const env: Env = { DB: db, GITHUB_TOKEN: "ghp_unit_test" };
  const cache = new FakeCache();
  const ctx = new FakeCtx();
  const releasesTag = "https://github.com/Lzjin426/fullfold/releases/tag/v0.1.9";
  const { runtime, calls } = makeRuntime({
    cache,
    upstream: async (url) => {
      if (url === "https://api.github.com/repos/Lzjin426/fullfold/releases/latest") {
        return new Response("rate limited", { status: 403 });
      }
      if (url === "https://github.com/Lzjin426/fullfold/releases/latest") {
        return new Response(null, { status: 302, headers: { location: releasesTag } });
      }
      if (url === "https://github.com/Lzjin426/fullfold/releases/expanded_assets/v0.1.9") {
        return new Response(
          webAssetsHtml(
            "v0.1.9",
            WEB_ASSETS,
            `<a href="/Lzjin426/fullfold/releases/download/v0.1.8/NotForThisRelease.zip">old</a>
             <a href="/someone/else/releases/download/v0.1.9/Fake.zip">fake</a>`,
          ),
          { status: 200, headers: { "content-type": "text/html" } },
        );
      }
      throw new Error(`unexpected url: ${url}`);
    },
  });
  const response = await handleRequest(
    new Request("https://api.fullfold.xyz/v1/latest.json", {
      headers: {
        "X-Fullfold-Version": "0.1.9",
        "X-Fullfold-OS": "macos",
        "X-Fullfold-Arch": "aarch64",
      },
    }),
    env,
    ctx,
    runtime,
  );
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("X-Fullfold-Cache"), "MISS");
  const payload = await response.json() as Record<string, unknown>;
  assert.deepEqual(Object.keys(payload).sort(), [
    "assets",
    "body",
    "html_url",
    "published_at",
    "tag_name",
  ]);
  assert.equal(payload.tag_name, "v0.1.9");
  assert.equal(payload.html_url, releasesTag);
  assert.equal(payload.body, null);
  assert.equal(payload.published_at, null);
  const assets = payload.assets as Array<Record<string, unknown>>;
  assert.deepEqual(assets.map((item) => item.name), WEB_ASSETS);
  for (const item of assets) {
    assert.equal(
      item.browser_download_url,
      `https://github.com/Lzjin426/fullfold/releases/download/v0.1.9/${item.name}`,
    );
    assert.equal(item.size, null);
  }
  assert.equal(calls.length, 3);
  for (const call of calls.slice(1)) {
    const headers = call.init?.headers as Record<string, string>;
    assert.equal("Authorization" in headers, false, "网页回退不得发送 Token");
    assert.equal(headers["User-Agent"], "Fullfold-Update-Relay");
  }
  assert.equal(calls[1].init?.redirect, "manual");
  await ctx.flush();

  const stored = db.rows("SELECT payload_json FROM latest_release_cache WHERE id = 1");
  assert.equal(stored.length, 1);
  assert.equal(JSON.parse(String(stored[0].payload_json)).tag_name, "v0.1.9");
  const checks = db.rows("SELECT version, check_count FROM daily_update_checks");
  assert.deepEqual(checks.map((row) => [row.version, Number(row.check_count)]), [["0.1.9", 1]]);
  assert.equal(cache.puts, 1);

  // 二次请求走边缘缓存，不再访问任何上游。
  const hit = await getLatest(env, runtime);
  assert.equal(hit.headers.get("X-Fullfold-Cache"), "HIT");
  assert.equal(calls.length, 3);
});

test("latest relay web fallback fails closed when redirect or assets are invalid", async () => {
  const cases: Array<[string, (url: string) => Promise<Response>]> = [
    [
      "expanded_assets 500",
      async (url) => {
        if (url.includes("api.github.com")) return new Response("err", { status: 500 });
        if (url.endsWith("/releases/latest")) {
          return new Response(null, {
            status: 302,
            headers: { location: "/Lzjin426/fullfold/releases/tag/v0.1.9" },
          });
        }
        return new Response("bad gateway", { status: 502 });
      },
    ],
    [
      "expanded_assets has no matching tag",
      async (url) => {
        if (url.includes("api.github.com")) throw new Error("network down");
        if (url.endsWith("/releases/latest")) {
          return new Response(null, {
            status: 302,
            headers: { location: "https://github.com/Lzjin426/fullfold/releases/tag/v0.1.9" },
          });
        }
        return new Response(webAssetsHtml("v0.1.8", ["Fullfold-v0.1.8-macos-arm64.dmg"]), {
          status: 200,
        });
      },
    ],
    [
      "latest redirect points elsewhere",
      async (url) => {
        if (url.includes("api.github.com")) return new Response("err", { status: 429 });
        return new Response(null, {
          status: 302,
          headers: { location: "/login?return_to=%2FLzjin426%2Ffullfold" },
        });
      },
    ],
  ];
  for (const [name, upstream] of cases) {
    const db = new FakeD1();
    const cache = new FakeCache();
    const { runtime } = makeRuntime({ cache, upstream });
    const response = await getLatest({ DB: db }, runtime);
    assert.equal(response.status, 502, name);
    assert.equal(cache.puts, 0, `${name} 不得写入边缘缓存`);
    assert.equal(db.rows("SELECT * FROM latest_release_cache").length, 0, name);
    assert.equal(db.rows("SELECT * FROM daily_update_checks").length, 0, name);
  }
});

test("routing rejects unknown paths and wrong methods", async () => {
  const env: Env = { DB: new FakeD1() };
  const { runtime } = makeRuntime();
  const ctx = new FakeCtx();
  assert.equal(
    (await handleRequest(new Request("https://api.fullfold.xyz/nope"), env, ctx, runtime)).status,
    404,
  );
  assert.equal(
    (await handleRequest(new Request("https://api.fullfold.xyz/v1/telemetry"), env, ctx, runtime)).status,
    405,
  );
  assert.equal(
    (await handleRequest(new Request("https://api.fullfold.xyz/v1/latest.json", { method: "POST" }), env, ctx, runtime)).status,
    405,
  );
  assert.equal(
    (await handleRequest(new Request("https://api.fullfold.xyz/v1/stats", { method: "POST" }), env, ctx, runtime)).status,
    405,
  );
});
