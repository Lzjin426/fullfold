// 离线自动化测试：零外部依赖，不访问真实 GitHub / Cloudflare 网络。

import test from "node:test";
import assert from "node:assert/strict";

import {
  MAX_SCREENSHOT_BYTES,
  MAX_REQUEST_BYTES,
} from "../src/constants.ts";
import { handleRequest } from "../src/index.ts";
import { createMemoryRateLimiter } from "../src/rate_limit.ts";
import type {
  Env,
  ExecutionContext,
  RateLimiterLike,
  RateLimitResult,
  R2BucketLike,
  Runtime,
} from "../src/types.ts";

const NOW = new Date("2026-12-21T08:00:00.000Z");
const PNG_BYTES = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4,
]);
const JPEG_BYTES = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 5, 6, 7, 8]);
const GIF_BYTES = new Uint8Array([0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 2]);
const WEBP_BYTES = new Uint8Array([
  0x52, 0x49, 0x46, 0x46, 4, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 9,
]);
const SECRET_TOKEN = "unit-test-fine-grained-token";
const REPO = "alice/fullfold-feedback";
const PUBLIC_BASE = "https://img.example.com";
const WORKER_ORIGIN = "https://feedback.example.com";

class FakeCtx implements ExecutionContext {
  tasks: Promise<unknown>[] = [];
  waitUntil(promise: Promise<unknown>): void {
    this.tasks.push(promise);
  }
}

class FakeR2 implements R2BucketLike {
  objects = new Map<string, { bytes: Uint8Array; contentType?: string }>();
  puts = 0;
  deletes: string[] = [];

  async put(
    key: string,
    value: ArrayBuffer | Uint8Array,
    options?: { httpMetadata?: { contentType?: string } },
  ): Promise<void> {
    this.puts += 1;
    const bytes = value instanceof Uint8Array ? new Uint8Array(value) : new Uint8Array(value);
    this.objects.set(key, { bytes, contentType: options?.httpMetadata?.contentType });
  }

  async get(key: string) {
    const hit = this.objects.get(key);
    if (!hit) return null;
    return {
      body: hit.bytes,
      httpMetadata: { contentType: hit.contentType },
      size: hit.bytes.length,
    };
  }

  async delete(key: string | string[]): Promise<void> {
    for (const item of Array.isArray(key) ? key : [key]) {
      this.deletes.push(item);
      this.objects.delete(item);
    }
  }
}

interface UpstreamCall {
  url: string;
  method: string;
  headers: Record<string, string>;
  body?: unknown;
}

interface RuntimeOptions {
  github?: (call: UpstreamCall) => Response | Promise<Response>;
  now?: () => Date;
  ids?: string[];
  rateLimiter?: RateLimiterLike;
}

let idCounter = 0;

function nextId(): string {
  idCounter += 1;
  const hex = idCounter.toString(16).padStart(4, "0");
  return `00000000-0000-4000-8000-00000000${hex}`;
}

function makeRuntime(options: RuntimeOptions = {}): {
  runtime: Runtime;
  calls: UpstreamCall[];
} {
  const calls: UpstreamCall[] = [];
  const pendingIds = options.ids ? [...options.ids] : null;
  const runtime: Runtime = {
    fetchImpl: async (url, init) => {
      const headers: Record<string, string> = {};
      const rawHeaders = new Headers(init?.headers);
      rawHeaders.forEach((value, key) => {
        headers[key] = value;
      });
      const call: UpstreamCall = {
        url,
        method: init?.method ?? "GET",
        headers,
        body: typeof init?.body === "string" ? init.body : undefined,
      };
      calls.push(call);
      if (!options.github) throw new Error("unexpected upstream call");
      return options.github(call);
    },
    now: options.now ?? (() => NOW),
    randomId: () => (pendingIds ? pendingIds.shift() ?? nextId() : nextId()),
    rateLimiter: options.rateLimiter ?? createMemoryRateLimiter(),
  };
  return { runtime, calls };
}

function makeEnv(bucket?: FakeR2 | null): Env {
  return {
    GITHUB_TOKEN: SECRET_TOKEN,
    GITHUB_FEEDBACK_REPO: REPO,
    R2_PUBLIC_BASE: PUBLIC_BASE,
    SCREENSHOTS: bucket === null ? undefined : bucket ?? new FakeR2(),
  };
}

interface CreateOptions {
  kind?: string | null;
  description?: string | null;
  screenshots?: Array<{ bytes: Uint8Array; type?: string; name?: string }> | null;
  fields?: Record<string, string>;
  diagnostics?: string | null;
  appVersion?: string | null;
  osVersion?: string | null;
  headers?: Record<string, string>;
}

async function createFeedbackRequest(
  env: Env,
  runtime: Runtime,
  options: CreateOptions = {},
): Promise<Response> {
  const form = new FormData();
  const kind = options.kind === undefined ? "bug" : options.kind;
  if (kind !== null) form.append("kind", kind);
  const description = options.description === undefined ? "设置页点击检查更新没有反应" : options.description;
  if (description !== null) form.append("description", description);
  const appVersion = options.appVersion === undefined ? "0.1.6" : options.appVersion;
  if (appVersion !== null) form.append("app_version", appVersion);
  const osVersion = options.osVersion === undefined ? "Windows 11 10.0.22631" : options.osVersion;
  if (osVersion !== null) form.append("os_version", osVersion);
  const diagnostics = options.diagnostics === undefined ? "2026-12-21T00:00:00Z INFO fullfold 启动" : options.diagnostics;
  if (diagnostics !== null) form.append("diagnostics", diagnostics);
  const screenshots = options.screenshots === undefined
    ? [{ bytes: PNG_BYTES }]
    : options.screenshots;
  if (screenshots !== null) {
    for (const screenshot of screenshots) {
      form.append(
        "screenshots",
        new Blob([screenshot.bytes as BlobPart], { type: screenshot.type ?? "image/png" }),
        screenshot.name ?? "screenshot.png",
      );
    }
  }
  for (const [key, value] of Object.entries(options.fields ?? {})) {
    form.append(key, value);
  }
  return handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback`, {
      method: "POST",
      headers: options.headers,
      body: form,
    }),
    env,
    new FakeCtx(),
    runtime,
  );
}

function githubCreateOk(number = 321): (call: UpstreamCall) => Response {
  return (call) => {
    if (call.method === "POST" && call.url.endsWith(`/repos/${REPO}/issues`)) {
      return new Response(JSON.stringify({ number }), { status: 201 });
    }
    throw new Error(`unexpected github call ${call.method} ${call.url}`);
  };
}

test("create feedback uploads screenshots, creates private issue with status label and diagnostics", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({
    github: githubCreateOk(321),
    ids: [
      "11111111-1111-4111-8111-111111111111",
      "22222222-2222-4222-8222-222222222222",
    ],
  });
  const response = await createFeedbackRequest(env, runtime, {
    kind: "suggestion",
    description: "  希望增加夜间模式快捷键\n第二行补充说明  ",
    screenshots: [
      { bytes: PNG_BYTES, type: "image/png", name: "local-name.png" },
      { bytes: JPEG_BYTES, type: "application/octet-stream", name: "local-name-2.jpg" },
    ],
    diagnostics: "line <tag> & ok",
  });
  assert.equal(response.status, 201);
  const body = await response.json() as Record<string, unknown>;
  assert.equal(body.ok, true);
  assert.equal(body.number, 321);
  assert.equal(body.tracking_id, "321");
  assert.deepEqual(body.images, [
    "/v1/feedback/images/11111111-1111-4111-8111-111111111111.png",
    "/v1/feedback/images/22222222-2222-4222-8222-222222222222.jpg",
  ]);

  // R2 中按规范 key + 嗅探出的真实内容类型保存，不保存原始文件名。
  assert.equal(bucket.puts, 2);
  assert.equal(bucket.objects.get("11111111-1111-4111-8111-111111111111.png")?.contentType, "image/png");
  assert.equal(bucket.objects.get("22222222-2222-4222-8222-222222222222.jpg")?.contentType, "image/jpeg");

  assert.equal(calls.length, 1);
  const call = calls[0];
  assert.equal(call.method, "POST");
  assert.equal(call.url, "https://api.github.com/repos/alice/fullfold-feedback/issues");
  assert.equal(call.headers.authorization, `Bearer ${SECRET_TOKEN}`);
  assert.equal(call.headers.accept, "application/vnd.github+json");
  const payload = JSON.parse(String(call.body)) as { title: string; body: string; labels: string[] };
  assert.equal(payload.title, "希望增加夜间模式快捷键");
  assert.deepEqual(payload.labels, ["已收到"]);
  assert.ok(payload.body.includes("**反馈类型**：功能建议"));
  assert.ok(payload.body.includes("希望增加夜间模式快捷键\n第二行补充说明"));
  assert.ok(payload.body.includes("- 软件版本：0.1.6"));
  assert.ok(payload.body.includes("- 系统版本：Windows 11 10.0.22631"));
  assert.ok(payload.body.includes("line &lt;tag&gt; &amp; ok"));
  assert.ok(payload.body.includes(`![截图 1](${PUBLIC_BASE}/11111111-1111-4111-8111-111111111111.png)`));
  assert.ok(payload.body.includes(`![截图 2](${PUBLIC_BASE}/22222222-2222-4222-8222-222222222222.jpg)`));
  assert.ok(!payload.body.includes("local-name"));
  assert.ok(!payload.body.includes("C:\\"));
  const serialized = JSON.stringify(body);
  assert.ok(!serialized.includes(SECRET_TOKEN));
});

test("create feedback accepts long description up to limit, 0 screenshots and diagnostics off", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({ github: githubCreateOk(88) });
  const longText = "长".repeat(8000);
  const response = await createFeedbackRequest(env, runtime, {
    description: longText,
    screenshots: [],
    appVersion: null,
    osVersion: null,
    diagnostics: null,
  });
  assert.equal(response.status, 201);
  assert.equal(bucket.puts, 0);
  assert.equal(calls.length, 1);
  const payload = JSON.parse(String(calls[0].body)) as { body: string; title: string };
  assert.ok(payload.body.includes(longText));
  assert.ok(!payload.body.includes("### 诊断信息"));
  assert.ok(!payload.body.includes("### 截图"));
  assert.equal(Array.from(payload.title).length, 72);
  assert.ok(payload.title.endsWith("…"));
});

test("create feedback falls back to worker image URL when R2 custom base is unset", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  env.R2_PUBLIC_BASE = "";
  const { runtime, calls } = makeRuntime({
    github: githubCreateOk(91),
    ids: ["33333333-3333-4333-8333-333333333333"],
  });
  const response = await createFeedbackRequest(env, runtime, {
    screenshots: [{ bytes: WEBP_BYTES, type: "image/webp" }],
  });
  assert.equal(response.status, 201);
  const payload = JSON.parse(String(calls[0].body)) as { body: string };
  assert.ok(payload.body.includes(`(${WORKER_ORIGIN}/v1/feedback/images/33333333-3333-4333-8333-333333333333.webp)`));
});

test("create feedback cleans up uploaded screenshots when GitHub issue creation fails", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime } = makeRuntime({
    github: () => new Response("boom", { status: 500 }),
    ids: ["44444444-4444-4444-8444-444444444444"],
  });
  const response = await createFeedbackRequest(env, runtime, {
    screenshots: [{ bytes: PNG_BYTES }],
  });
  assert.equal(response.status, 502);
  assert.deepEqual(await response.json(), { ok: false, error: "github_error" });
  assert.equal(bucket.objects.size, 0);
  assert.deepEqual(bucket.deletes, ["44444444-4444-4444-8444-444444444444.png"]);
});

test("create feedback rejects invalid or oversized input before touching GitHub or R2", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({ github: githubCreateOk() });
  const oversized = new Uint8Array(MAX_SCREENSHOT_BYTES + 1);
  const tooMany = [PNG_BYTES, PNG_BYTES, PNG_BYTES, PNG_BYTES].map((bytes) => ({ bytes }));
  const cases: Array<[CreateOptions, number, string]> = [
    [{ description: null }, 400, "empty_description"],
    [{ description: "   \n\t " }, 400, "empty_description"],
    [{ description: "a".repeat(8001) }, 400, "description_too_long"],
    [{ kind: "contact" }, 400, "invalid_kind"],
    [{ kind: null }, 400, "invalid_kind"],
    [{ screenshots: tooMany }, 400, "too_many_screenshots"],
    [{ screenshots: [{ bytes: new Uint8Array([1, 2, 3, 4]) }] }, 400, "invalid_screenshot_type"],
    [{ screenshots: [{ bytes: new Uint8Array(0) }] }, 400, "invalid_screenshot"],
    [{ screenshots: [{ bytes: oversized }] }, 400, "screenshot_too_large"],
    [{ diagnostics: "x".repeat(64 * 1024 + 1) }, 400, "diagnostics_too_large"],
    [{ fields: { contact: "alice@example.com" } }, 400, "unknown_field:contact"],
    [{ fields: { kind: "bug" } }, 400, "duplicate_field:kind"],
    [{ appVersion: "1.0\n2.0" }, 400, "invalid_app_version"],
    [{ osVersion: "Windows\u00007" }, 400, "invalid_os_version"],
  ];
  let caseIp = 0;
  for (const [options, status, error] of cases) {
    caseIp += 1;
    const response = await createFeedbackRequest(env, runtime, {
      ...options,
      headers: { "CF-Connecting-IP": `203.0.113.${caseIp}`, ...(options.headers ?? {}) },
    });
    assert.equal(response.status, status, `${error}`);
    assert.deepEqual(await response.json(), { ok: false, error });
  }

  // 声明超大 Content-Length 直接 413，不解析正文。
  const tooLarge = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback`, {
      method: "POST",
      headers: {
        "content-length": String(MAX_REQUEST_BYTES + 1),
        "CF-Connecting-IP": "203.0.113.200",
      },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(tooLarge.status, 413);
  assert.deepEqual(await tooLarge.json(), { ok: false, error: "payload_too_large" });

  assert.equal(calls.length, 0, "非法请求不得调用 GitHub");
  assert.equal(bucket.puts, 0, "非法请求不得写入 R2");
});

test("status returns mapped label, only official replies and worker image paths", async () => {
  const imageKeyA = "55555555-5555-4555-8555-555555555555.png";
  const imageKeyB = "66666666-6666-4666-8666-666666666666.jpg";
  const body = [
    "### 问题描述",
    "",
    "描述",
    "",
    "### 截图",
    "",
    "<!-- fullfold:images:start -->",
    `![截图 1](${PUBLIC_BASE}/${imageKeyA})`,
    `![截图 2](${WORKER_ORIGIN}/v1/feedback/images/${imageKeyB})`,
    "![外链](https://evil.example.com/not-ours.png)",
    "<!-- fullfold:images:end -->",
  ].join("\n");
  const env = makeEnv(new FakeR2());
  const { runtime, calls } = makeRuntime({
    github: (call) => {
      if (call.url.endsWith(`/repos/${REPO}/issues/321`)) {
        return new Response(JSON.stringify({
          number: 321,
          title: "设置页点击检查更新没有反应",
          body,
          labels: [{ name: "已收到" }, { name: "排查中" }],
          created_at: "2026-12-21T01:02:03Z",
        }), { status: 200 });
      }
      if (call.url.includes(`/repos/${REPO}/issues/321/comments`)) {
        return new Response(JSON.stringify([
          { body: "内部排查：检查日志", created_at: "2026-12-21T02:00:00Z" },
          { body: "回复：已定位，下一版修复\n感谢反馈", created_at: "2026-12-21T03:00:00Z" },
          { body: "回复:ASCII 冒号也兼容", created_at: "2026-12-21T04:00:00Z" },
          { body: "  回复：前导空白", created_at: "2026-12-21T05:00:00Z" },
          { body: "回复：   ", created_at: "2026-12-21T06:00:00Z" },
        ]), { status: 200 });
      }
      throw new Error(`unexpected ${call.url}`);
    },
  });
  const response = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/321`, {
      headers: { "CF-Connecting-IP": "203.0.113.9" },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(response.status, 200);
  assert.equal(response.headers.get("cache-control"), "no-store");
  const json = await response.json() as Record<string, any>;
  assert.equal(json.ok, true);
  assert.equal(json.number, 321);
  assert.equal(json.status, "investigating");
  assert.equal(json.status_label, "排查中");
  assert.equal(json.title, "设置页点击检查更新没有反应");
  assert.equal(json.created_at, "2026-12-21T01:02:03Z");
  assert.deepEqual(json.images, [
    `/v1/feedback/images/${imageKeyA}`,
    `/v1/feedback/images/${imageKeyB}`,
  ]);
  assert.deepEqual(json.replies, [
    { body: "已定位，下一版修复\n感谢反馈", created_at: "2026-12-21T03:00:00Z" },
    { body: "ASCII 冒号也兼容", created_at: "2026-12-21T04:00:00Z" },
    { body: "前导空白", created_at: "2026-12-21T05:00:00Z" },
  ]);
  const serialized = JSON.stringify(json);
  assert.ok(!serialized.includes("内部排查"));
  assert.ok(!serialized.includes("evil.example.com"));
  assert.ok(!serialized.includes(SECRET_TOKEN));
  assert.equal(calls.length, 2);
  assert.equal(calls[0].headers.authorization, `Bearer ${SECRET_TOKEN}`);
});

test("status maps all four GitHub status labels with safe fallback", async () => {
  const cases: Array<[string[], string, string]> = [
    [["已收到"], "received", "已收到"],
    [["排查中"], "investigating", "排查中"],
    [["已修复"], "fixed", "已修复"],
    [["暂不计划"], "wontfix", "暂不计划"],
    [[], "received", "已收到"],
    [["其他标签"], "received", "已收到"],
    [["排查中", "已修复"], "fixed", "已修复"],
  ];
  for (const [labels, expected, label] of cases) {
    const env = makeEnv(new FakeR2());
    const { runtime } = makeRuntime({
      github: (call) => {
        if (call.url.endsWith(`/issues/7`)) {
          return new Response(JSON.stringify({ number: 7, title: "t", body: "", labels }), { status: 200 });
        }
        return new Response(JSON.stringify([]), { status: 200 });
      },
    });
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}/v1/feedback/7`),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, 200);
    const json = await response.json() as Record<string, unknown>;
    assert.equal(json.status, expected, JSON.stringify(labels));
    assert.equal(json.status_label, label, JSON.stringify(labels));
    assert.deepEqual(json.images, []);
    assert.deepEqual(json.replies, []);
  }
});

test("status and images surface upstream/not-found/method errors", async () => {
  const env = makeEnv(new FakeR2());
  for (const [github, status, error] of [
    [() => new Response("missing", { status: 404 }), 404, "not_found"],
    [() => new Response("oops", { status: 500 }), 502, "github_error"],
    [() => { throw new Error("offline"); }, 502, "github_error"],
  ] as Array<[() => Response, number, string]>) {
    const { runtime } = makeRuntime({ github });
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}/v1/feedback/99`),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, status);
    assert.deepEqual(await response.json(), { ok: false, error });
  }

  const { runtime } = makeRuntime();
  for (const path of ["abc", "0", "-1", "12x"]) {
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}/v1/feedback/${path}`),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, 400, path);
    assert.deepEqual(await response.json(), { ok: false, error: "invalid_issue_number" });
  }
});

test("image proxy serves R2 objects with strict key validation", async () => {
  const bucket = new FakeR2();
  const key = "77777777-7777-4777-8777-777777777777.png";
  await bucket.put(key, PNG_BYTES, { httpMetadata: { contentType: "image/png" } });
  const env = makeEnv(bucket);
  const { runtime } = makeRuntime();
  const ok = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${key}`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(ok.status, 200);
  assert.equal(ok.headers.get("content-type"), "image/png");
  assert.ok(ok.headers.get("cache-control")?.includes("immutable"));
  assert.equal(ok.headers.get("x-content-type-options"), "nosniff");
  assert.deepEqual(new Uint8Array(await ok.arrayBuffer()), PNG_BYTES);

  const badKey = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/..%2Fsecret.png`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(badKey.status, 400);
  assert.deepEqual(await badKey.json(), { ok: false, error: "invalid_image_key" });

  const missing = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/88888888-8888-4888-8888-888888888888.png`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(missing.status, 404);

  const noBucket = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${key}`),
    makeEnv(null),
    new FakeCtx(),
    runtime,
  );
  assert.equal(noBucket.status, 503);
  assert.deepEqual(await noBucket.json(), { ok: false, error: "screenshot_storage_not_configured" });

  const wrongMethod = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${key}`, { method: "POST" }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(wrongMethod.status, 405);
});

test("missing deployment credentials fail gracefully without leaking secrets", async () => {
  const { runtime, calls } = makeRuntime({ github: githubCreateOk() });
  const emptyEnv: Env = {};
  const create = await createFeedbackRequest(emptyEnv, runtime);
  assert.equal(create.status, 503);
  assert.deepEqual(await create.json(), { ok: false, error: "service_not_configured" });

  const status = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/12`),
    { GITHUB_TOKEN: SECRET_TOKEN, GITHUB_FEEDBACK_REPO: "bad repo" },
    new FakeCtx(),
    runtime,
  );
  assert.equal(status.status, 503);
  assert.deepEqual(await status.json(), { ok: false, error: "service_not_configured" });

  const noBucket = await createFeedbackRequest(
    { ...makeEnv(null), SCREENSHOTS: undefined },
    runtime,
  );
  assert.equal(noBucket.status, 503);
  assert.deepEqual(await noBucket.json(), { ok: false, error: "screenshot_storage_not_configured" });
  assert.equal(calls.length, 0);
});

test("rate limiting blocks repeated submissions per fingerprinted client without storing raw IP", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const capturedKeys: string[] = [];
  const inner = createMemoryRateLimiter();
  const spy: RateLimiterLike = {
    check(key: string, limit: number, windowSeconds: number, nowMs: number): RateLimitResult {
      capturedKeys.push(key);
      return inner.check(key, limit, windowSeconds, nowMs);
    },
  };
  let nowMs = NOW.getTime();
  let number = 100;
  const { runtime, calls } = makeRuntime({
    github: () => new Response(JSON.stringify({ number: number++ }), { status: 201 }),
    now: () => new Date(nowMs),
    rateLimiter: spy,
  });
  const ip = "203.0.113.77";
  for (let i = 0; i < 5; i += 1) {
    const response = await createFeedbackRequest(env, runtime, {
      screenshots: [],
      headers: { "CF-Connecting-IP": ip },
    });
    assert.equal(response.status, 201, `request ${i}`);
  }
  const blocked = await createFeedbackRequest(env, runtime, {
    screenshots: [],
    headers: { "CF-Connecting-IP": ip },
  });
  assert.equal(blocked.status, 429);
  const blockedJson = await blocked.json() as { error: string };
  assert.equal(blockedJson.error, "rate_limited");
  const retryAfter = Number(blocked.headers.get("retry-after"));
  assert.ok(retryAfter > 0 && retryAfter <= 600);
  assert.equal(calls.length, 5, "限流后不得再调用 GitHub");

  const otherClient = await createFeedbackRequest(env, runtime, {
    screenshots: [],
    headers: { "CF-Connecting-IP": "203.0.113.78" },
  });
  assert.equal(otherClient.status, 201);

  nowMs += 10 * 60 * 1000 + 1000;
  const afterWindow = await createFeedbackRequest(env, runtime, {
    screenshots: [],
    headers: { "CF-Connecting-IP": ip },
  });
  assert.equal(afterWindow.status, 201);

  assert.ok(capturedKeys.length > 0);
  for (const key of capturedKeys) {
    assert.ok(!key.includes(ip), "限流桶 key 不能包含原始 IP");
    assert.ok(!key.includes("203.0.113"), "限流桶 key 不能包含原始网段");
  }
});

test("routing rejects unknown paths and wrong methods", async () => {
  const env = makeEnv(new FakeR2());
  const { runtime } = makeRuntime();
  const request = async (path: string, method = "GET") => {
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}${path}`, { method }),
      env,
      new FakeCtx(),
      runtime,
    );
    return response;
  };
  assert.equal((await request("/nope")).status, 404);
  assert.equal((await request("/v1/feedback", "GET")).status, 405);
  assert.equal((await request("/v1/feedback/12", "POST")).status, 405);
  assert.equal((await request("/v1/feedback/images/x.png", "PUT")).status, 405);
  const getMethod = await request("/v1/feedback", "GET");
  assert.equal(getMethod.headers.get("allow"), "POST");
});
