// 离线自动化测试：零外部依赖，不访问真实 GitHub / Cloudflare 网络。

import test from "node:test";
import assert from "node:assert/strict";

import {
  MAX_SCREENSHOT_BYTES,
  MAX_REQUEST_BYTES,
  TRACKING_TOKEN_HEADER,
} from "../src/constants.ts";
import { deriveImageToken, deriveTrackingToken } from "../src/token.ts";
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
const TOKEN_SECRET = "unit-test-feedback-capability-secret";
const REPO = "alice/fullfold-feedback";
const WORKER_ORIGIN = "https://feedback.example.com";

async function tokenHeader(number: number): Promise<Record<string, string>> {
  return { [TRACKING_TOKEN_HEADER]: await deriveTrackingToken(TOKEN_SECRET, number) };
}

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
    FEEDBACK_TOKEN_SECRET: TOKEN_SECRET,
    SCREENSHOTS: bucket === null ? undefined : bucket ?? new FakeR2(),
  };
}

interface CreateOptions {
  kind?: string | null;
  description?: string | null;
  screenshots?: Array<{ bytes: Uint8Array; type?: string; name?: string }> | null;
  fields?: Record<string, string>;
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

test("create feedback uploads screenshots and creates private issue with status label and basic info", async () => {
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
  });
  assert.equal(response.status, 201);
  const body = await response.json() as Record<string, unknown>;
  assert.equal(body.ok, true);
  assert.equal(body.number, 321);
  assert.equal(body.tracking_id, "321");
  assert.equal(body.token, await deriveTrackingToken(TOKEN_SECRET, 321));
  assert.deepEqual(body.images, [
    "/v1/feedback/images/11111111-1111-4111-8111-111111111111.png?n=321",
    "/v1/feedback/images/22222222-2222-4222-8222-222222222222.jpg?n=321",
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
  assert.ok(payload.body.includes("### 基础信息"));
  assert.ok(payload.body.includes("- 软件版本：0.1.6"));
  assert.ok(payload.body.includes("- 系统版本：Windows 11 10.0.22631"));
  assert.ok(!payload.body.includes("<details>"));
  assert.ok(!payload.body.includes("脱敏日志"));
  const key1 = "11111111-1111-4111-8111-111111111111.png";
  const key2 = "22222222-2222-4222-8222-222222222222.jpg";
  const sig1 = await deriveImageToken(TOKEN_SECRET, key1);
  const sig2 = await deriveImageToken(TOKEN_SECRET, key2);
  assert.ok(payload.body.includes(`![截图 1](${WORKER_ORIGIN}/v1/feedback/images/${key1}?sig=${sig1})`));
  assert.ok(payload.body.includes(`![截图 2](${WORKER_ORIGIN}/v1/feedback/images/${key2}?sig=${sig2})`));
  assert.ok(!payload.body.includes("img.example.com"), "不得再输出公开 R2 子域直链");
  assert.ok(!payload.body.includes(String(body.token)), "Issue 正文不得泄漏追踪 token");
  assert.ok(!payload.body.includes("local-name"));
  assert.ok(!payload.body.includes("C:\\"));
  const serialized = JSON.stringify(body);
  assert.ok(!serialized.includes(SECRET_TOKEN));
  assert.ok(!serialized.includes(TOKEN_SECRET));
});

test("legacy diagnostics field is accepted and ignored without appearing in issue body", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({ github: githubCreateOk(89) });
  for (const [index, diag] of [
    "2026-12-21T00:00:00Z INFO fullfold 启动 token=secret-path",
    "x".repeat(64 * 1024 + 1),
    "line with \u0000 nul and <script>alert(1)</script>",
  ].entries()) {
    const form = new FormData();
    form.append("kind", "bug");
    form.append("description", `旧客户端反馈 ${index}`);
    form.append("app_version", "0.1.5");
    form.append("os_version", "Windows 11 10.0.22631");
    form.append("diagnostics", diag);
    form.append("diagnostics", "duplicate legacy value");
    form.append("screenshots", new Blob([PNG_BYTES as BlobPart], { type: "image/png" }), "shot.png");
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}/v1/feedback`, {
        method: "POST",
        headers: { "CF-Connecting-IP": `203.0.113.${120 + index}` },
        body: form,
      }),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, 201, `legacy diagnostics case ${index}`);
  }
  assert.equal(calls.length, 3);
  for (const [index, call] of calls.entries()) {
    const payload = JSON.parse(String(call.body)) as { body: string };
    assert.ok(payload.body.includes(`旧客户端反馈 ${index}`));
    assert.ok(payload.body.includes("- 软件版本：0.1.5"));
    assert.ok(payload.body.includes("- 系统版本：Windows 11 10.0.22631"));
    assert.ok(!payload.body.includes("diagnostics"));
    assert.ok(!payload.body.includes("<details>"));
    assert.ok(!payload.body.includes("脱敏日志"));
    assert.ok(!payload.body.includes("secret-path"));
    assert.ok(!payload.body.includes("duplicate legacy value"));
    assert.ok(!payload.body.includes("script"));
  }
});

test("create feedback accepts long description up to limit, 0 screenshots and missing optional metadata", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({ github: githubCreateOk(88) });
  const longText = "长".repeat(8000);
  const response = await createFeedbackRequest(env, runtime, {
    description: longText,
    screenshots: [],
    appVersion: null,
    osVersion: null,
  });
  assert.equal(response.status, 201);
  assert.equal(bucket.puts, 0);
  assert.equal(calls.length, 1);
  const payload = JSON.parse(String(calls[0].body)) as { body: string; title: string };
  assert.ok(payload.body.includes(longText));
  assert.ok(!payload.body.includes("### 基础信息"));
  assert.ok(!payload.body.includes("### 诊断信息"));
  assert.ok(!payload.body.includes("<details>"));
  assert.ok(!payload.body.includes("脱敏日志"));
  assert.ok(!payload.body.includes("### 截图"));
  assert.equal(Array.from(payload.title).length, 72);
  assert.ok(payload.title.endsWith("…"));
});

test("issue body embeds only signed worker image URLs (no public R2 base links)", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const uuid = "33333333-3333-4333-8333-333333333333";
  const key = `${uuid}.webp`;
  const { runtime, calls } = makeRuntime({
    github: githubCreateOk(91),
    ids: [uuid],
  });
  const response = await createFeedbackRequest(env, runtime, {
    screenshots: [{ bytes: WEBP_BYTES, type: "image/webp" }],
  });
  assert.equal(response.status, 201);
  const payload = JSON.parse(String(calls[0].body)) as { body: string };
  const sig = await deriveImageToken(TOKEN_SECRET, key);
  assert.ok(payload.body.includes(`(${WORKER_ORIGIN}/v1/feedback/images/${key}?sig=${sig})`));
  assert.ok(!payload.body.includes("img.example.com"));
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
    `![截图 1](${WORKER_ORIGIN}/v1/feedback/images/${imageKeyA}?sig=signed-a)`,
    `![截图 2](${WORKER_ORIGIN}/v1/feedback/images/${imageKeyB}?sig=signed-b)`,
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
          {
            body: "内部：内部排查：检查日志",
            created_at: "2026-12-21T02:00:00Z",
            author_association: "OWNER",
            user: { type: "User" },
          },
          {
            body: "回复：已定位，下一版修复\n感谢反馈",
            created_at: "2026-12-21T03:00:00Z",
            author_association: "OWNER",
            user: { type: "User" },
          },
          {
            body: "回复:ASCII 冒号也兼容",
            created_at: "2026-12-21T04:00:00Z",
            author_association: "MEMBER",
            user: { type: "User" },
          },
          {
            body: "  回复：前导空白",
            created_at: "2026-12-21T05:00:00Z",
            author_association: "COLLABORATOR",
            user: { type: "User" },
          },
          {
            body: "回复：   ",
            created_at: "2026-12-21T06:00:00Z",
            author_association: "OWNER",
            user: { type: "User" },
          },
        ]), { status: 200 });
      }
      throw new Error(`unexpected ${call.url}`);
    },
  });
  const response = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/321`, {
      headers: { "CF-Connecting-IP": "203.0.113.9", ...(await tokenHeader(321)) },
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
    `/v1/feedback/images/${imageKeyA}?n=321`,
    `/v1/feedback/images/${imageKeyB}?n=321`,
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

test("status syncs owner/maintainer comments by default and hides internal, bot and normal comments", async () => {
  const env = makeEnv(new FakeR2());
  const issueResponse = {
    number: 322,
    title: "反馈同步规则",
    body: "",
    labels: [{ name: "已收到" }],
    created_at: "2026-12-21T01:02:03Z",
  };
  const comments = [
    // 仓主 / 非 bot 维护者：默认自动同步，保留原始换行。
    {
      body: "测试恢复\n第二行保留",
      created_at: "2026-12-21T02:00:00Z",
      author_association: "OWNER",
      user: { type: "User" },
    },
    {
      body: "维护者文字回复",
      created_at: "2026-12-21T03:00:00Z",
      author_association: "MEMBER",
      user: { type: "User" },
    },
    {
      body: "协作者文字回复",
      created_at: "2026-12-21T04:00:00Z",
      author_association: "COLLABORATOR",
      user: { type: "User" },
    },
    // 旧回复前缀：只剥离开头一个，内部换行与第二个前缀保留。
    {
      body: "回复：旧前缀回复\n第二行",
      created_at: "2026-12-21T05:00:00Z",
      author_association: "OWNER",
      user: { type: "User" },
    },
    {
      body: "回复:回复：仅剥离一层",
      created_at: "2026-12-21T06:00:00Z",
      author_association: "MEMBER",
      user: { type: "User" },
    },
    // 内部备忘：三种前缀全部隐藏，即使带旧回复前缀。
    {
      body: "[内部] 仓主备注",
      created_at: "2026-12-21T07:00:00Z",
      author_association: "OWNER",
      user: { type: "User" },
    },
    {
      body: "  内部：全角冒号内部备注",
      created_at: "2026-12-21T08:00:00Z",
      author_association: "MEMBER",
      user: { type: "User" },
    },
    {
      body: "内部:半角冒号内部备注",
      created_at: "2026-12-21T09:00:00Z",
      author_association: "COLLABORATOR",
      user: { type: "User" },
    },
    {
      body: "回复：内部：带回复前缀的内部备注",
      created_at: "2026-12-21T10:00:00Z",
      author_association: "OWNER",
      user: { type: "User" },
    },
    {
      body: "回复: [内部] 带回复前缀的方括号内部备注",
      created_at: "2026-12-21T11:00:00Z",
      author_association: "OWNER",
      user: { type: "User" },
    },
    // bot：即使关联 OWNER/MEMBER 也不得同步。
    {
      body: "OWNER bot 评论",
      created_at: "2026-12-21T12:00:00Z",
      author_association: "OWNER",
      user: { type: "Bot" },
    },
    {
      body: "MEMBER bot 评论",
      created_at: "2026-12-21T13:00:00Z",
      author_association: "MEMBER",
      user: { type: "Bot" },
    },
    // 普通用户 / 未知身份：即使带旧回复前缀也忽略。
    {
      body: "普通用户评论",
      created_at: "2026-12-21T14:00:00Z",
      author_association: "NONE",
      user: { type: "User" },
    },
    {
      body: "回复：普通用户冒充官方",
      created_at: "2026-12-21T15:00:00Z",
      author_association: "CONTRIBUTOR",
      user: { type: "User" },
    },
    {
      body: "回复：缺少关联身份",
      created_at: "2026-12-21T16:00:00Z",
      user: { type: "User" },
    },
    // 空评论与仅前缀评论忽略。
    { body: "   \n  ", created_at: "2026-12-21T17:00:00Z", author_association: "OWNER", user: { type: "User" } },
    { body: "回复：  ", created_at: "2026-12-21T18:00:00Z", author_association: "OWNER", user: { type: "User" } },
  ];
  const { runtime } = makeRuntime({
    github: (call) => {
      if (call.url.endsWith(`/repos/${REPO}/issues/322`)) {
        return new Response(JSON.stringify(issueResponse), { status: 200 });
      }
      if (call.url.includes(`/repos/${REPO}/issues/322/comments`)) {
        return new Response(JSON.stringify(comments), { status: 200 });
      }
      throw new Error(`unexpected ${call.url}`);
    },
  });
  const response = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/322`, {
      headers: { "CF-Connecting-IP": "203.0.113.90", ...(await tokenHeader(322)) },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(response.status, 200);
  const json = await response.json() as Record<string, any>;
  assert.deepEqual(json.replies, [
    { body: "测试恢复\n第二行保留", created_at: "2026-12-21T02:00:00Z" },
    { body: "维护者文字回复", created_at: "2026-12-21T03:00:00Z" },
    { body: "协作者文字回复", created_at: "2026-12-21T04:00:00Z" },
    { body: "旧前缀回复\n第二行", created_at: "2026-12-21T05:00:00Z" },
    { body: "回复：仅剥离一层", created_at: "2026-12-21T06:00:00Z" },
  ]);
  const serialized = JSON.stringify(json);
  for (const hidden of [
    "仓主备注",
    "全角冒号内部备注",
    "半角冒号内部备注",
    "带回复前缀的内部备注",
    "带回复前缀的方括号内部备注",
    "OWNER bot 评论",
    "MEMBER bot 评论",
    "普通用户评论",
    "冒充官方",
    "缺少关联身份",
  ]) {
    assert.ok(!serialized.includes(hidden), `不应同步：${hidden}`);
  }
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
      new Request(`${WORKER_ORIGIN}/v1/feedback/7`, {
        headers: await tokenHeader(7),
      }),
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
      new Request(`${WORKER_ORIGIN}/v1/feedback/99`, {
        headers: await tokenHeader(99),
      }),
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

test("status rejects anonymous enumeration and wrong tokens without touching GitHub", async () => {
  const env = makeEnv(new FakeR2());
  let calls = 0;
  const { runtime } = makeRuntime({
    github: (call) => {
      calls += 1;
      if (call.url.endsWith(`/issues/1`)) {
        return new Response(JSON.stringify({ number: 1, title: "t", body: "", labels: [] }), { status: 200 });
      }
      if (call.url.includes(`/issues/1/comments`)) {
        return new Response(JSON.stringify([]), { status: 200 });
      }
      throw new Error(`unexpected ${call.url}`);
    },
  });
  for (const path of ["1", "2", "3", "12345"]) {
    const response = await handleRequest(
      new Request(`${WORKER_ORIGIN}/v1/feedback/${path}`, { headers: { "CF-Connecting-IP": `203.0.113.${path.length + 10}` } }),
      env,
      new FakeCtx(),
      runtime,
    );
    assert.equal(response.status, 404, `匿名枚举 ${path}`);
    assert.deepEqual(await response.json(), { ok: false, error: "not_found" });
    assert.equal(response.headers.get("cache-control"), "no-store");
  }
  const wrongToken = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/1`, {
      headers: { [TRACKING_TOKEN_HEADER]: "0".repeat(32), "CF-Connecting-IP": "203.0.113.30" },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(wrongToken.status, 404);
  const crossNumber = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/1`, {
      headers: { ...(await tokenHeader(2)), "CF-Connecting-IP": "203.0.113.31" },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(crossNumber.status, 404, "其它编号的合法 token 不得读取本条");
  assert.equal(calls, 0, "无效凭据不得触发 GitHub 查询");

  const valid = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/1`, {
      headers: { ...(await tokenHeader(1)), "CF-Connecting-IP": "203.0.113.32" },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(valid.status, 200);
  assert.equal(calls, 2);
});

test("image proxy requires signed capability or tracking token with issue ownership", async () => {
  const bucket = new FakeR2();
  const keyA = "77777777-7777-4777-8777-777777777777.png";
  const keyB = "99999999-9999-4999-8999-999999999999.jpg";
  await bucket.put(keyA, PNG_BYTES, { httpMetadata: { contentType: "image/png" } });
  await bucket.put(keyB, JPEG_BYTES, { httpMetadata: { contentType: "image/jpeg" } });
  const env = makeEnv(bucket);
  const sigA = await deriveImageToken(TOKEN_SECRET, keyA);
  const issueBody = [
    "### 截图",
    "",
    "<!-- fullfold:images:start -->",
    `![截图 1](${WORKER_ORIGIN}/v1/feedback/images/${keyA}?sig=${sigA})`,
    "<!-- fullfold:images:end -->",
  ].join("\n");
  let githubCalls = 0;
  const { runtime } = makeRuntime({
    github: (call) => {
      githubCalls += 1;
      if (call.url.endsWith(`/issues/555`)) {
        return new Response(JSON.stringify({
          number: 555,
          title: "t",
          body: issueBody,
          labels: [{ name: "已收到" }],
        }), { status: 200 });
      }
      throw new Error(`unexpected ${call.url}`);
    },
  });

  // 1) Issue 正文单图签名能力：正确 sig 可取图，错误/缺失 sig 一律 404。
  const signed = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}?sig=${sigA}`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(signed.status, 200);
  assert.equal(signed.headers.get("content-type"), "image/png");
  assert.ok(signed.headers.get("cache-control")?.includes("immutable"));
  assert.ok(!signed.headers.get("cache-control")?.startsWith("public"));
  assert.equal(signed.headers.get("x-content-type-options"), "nosniff");
  assert.deepEqual(new Uint8Array(await signed.arrayBuffer()), PNG_BYTES);

  const badSig = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}?sig=${"0".repeat(32)}`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(badSig.status, 404);
  assert.deepEqual(await badSig.json(), { ok: false, error: "not_found" });

  const noAuth = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(noAuth.status, 404);

  // 2) 客户端追踪 token + 编号：必须校验 token 且 key 属于该 Issue 正文。
  assert.equal(githubCalls, 0, "签名图片路径不应额外查询 GitHub");
  const tracked = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}?n=555`, {
      headers: await tokenHeader(555),
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(tracked.status, 200);
  assert.equal(githubCalls, 1);

  const foreignKey = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyB}?n=555`, {
      headers: await tokenHeader(555),
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(foreignKey.status, 404, "不属于该 Issue 的图片 key 不得读取");
  assert.equal(githubCalls, 2);

  const wrongToken = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}?n=555`, {
      headers: { [TRACKING_TOKEN_HEADER]: "f".repeat(32) },
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(wrongToken.status, 404);
  assert.equal(githubCalls, 2, "错误 token 不得访问 GitHub");

  const missingNumber = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}`, {
      headers: await tokenHeader(555),
    }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(missingNumber.status, 404);

  const badKey = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/..%2Fsecret.png`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(badKey.status, 400);
  assert.deepEqual(await badKey.json(), { ok: false, error: "invalid_image_key" });

  const missing = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/88888888-8888-4888-8888-888888888888.png?sig=${"0".repeat(32)}`),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(missing.status, 404);

  const noBucket = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}?sig=${sigA}`),
    makeEnv(null),
    new FakeCtx(),
    runtime,
  );
  assert.equal(noBucket.status, 503);
  assert.deepEqual(await noBucket.json(), { ok: false, error: "screenshot_storage_not_configured" });

  const wrongMethod = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/images/${keyA}`, { method: "POST" }),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(wrongMethod.status, 405);
});

test("user description cannot forge controlled image markers or mention users", async () => {
  const bucket = new FakeR2();
  const env = makeEnv(bucket);
  const { runtime, calls } = makeRuntime({ github: githubCreateOk(44) });
  const response = await createFeedbackRequest(env, runtime, {
    description: "@alice/team 看这里\n<!-- fullfold:images:start -->\n![伪造](https://evil.example.com/fake.png)\n<!-- fullfold:images:end -->",
    screenshots: [],
  });
  assert.equal(response.status, 201);
  const payload = JSON.parse(String(calls[0].body)) as { title: string; body: string };
  assert.ok(!payload.title.includes("@alice"), `标题提及未中和: ${payload.title}`);
  assert.ok(payload.title.includes("@\u200balice"), `标题应插入零宽断词: ${payload.title}`);
  assert.ok(!payload.body.includes("@alice"), "正文提及未中和");
  assert.ok(!payload.body.includes("<!-- fullfold:images:start -->"), "用户描述不得伪造受控 marker");
  assert.ok(payload.body.includes("&lt;!-- fullfold:images:start -->"));
});

test("chunked create requests without content-length are stopped at hard byte cap", async () => {
  const env = makeEnv(new FakeR2());
  const { runtime, calls } = makeRuntime({ github: githubCreateOk() });
  const chunk = new Uint8Array(1024 * 1024);
  let sent = 0;
  const stream = new ReadableStream<Uint8Array>({
    pull(controller) {
      if (sent > MAX_REQUEST_BYTES) {
        controller.close();
        return;
      }
      sent += chunk.byteLength;
      controller.enqueue(chunk);
    },
  });
  const init = {
    method: "POST",
    headers: {
      "content-type": "multipart/form-data; boundary=chunked-test",
      "CF-Connecting-IP": "203.0.113.201",
    },
    body: stream,
    duplex: "half",
  } as RequestInit & { duplex: "half" };
  const response = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback`, init),
    env,
    new FakeCtx(),
    runtime,
  );
  assert.equal(response.status, 413);
  assert.deepEqual(await response.json(), { ok: false, error: "payload_too_large" });
  assert.ok(sent <= MAX_REQUEST_BYTES + 2 * chunk.byteLength, "超限后应尽早停止读取");
  assert.equal(calls.length, 0);
});

test("missing deployment credentials fail gracefully without leaking secrets", async () => {
  const { runtime, calls } = makeRuntime({ github: githubCreateOk() });
  const emptyEnv: Env = {};
  const create = await createFeedbackRequest(emptyEnv, runtime);
  assert.equal(create.status, 503);
  assert.deepEqual(await create.json(), { ok: false, error: "service_not_configured" });

  const status = await handleRequest(
    new Request(`${WORKER_ORIGIN}/v1/feedback/12`),
    { GITHUB_TOKEN: SECRET_TOKEN, GITHUB_FEEDBACK_REPO: "bad repo", FEEDBACK_TOKEN_SECRET: TOKEN_SECRET },
    new FakeCtx(),
    runtime,
  );
  assert.equal(status.status, 503);
  assert.deepEqual(await status.json(), { ok: false, error: "service_not_configured" });

  const missingSecret = await createFeedbackRequest(
    {
      GITHUB_TOKEN: SECRET_TOKEN,
      GITHUB_FEEDBACK_REPO: REPO,
      SCREENSHOTS: new FakeR2(),
    },
    runtime,
  );
  assert.equal(missingSecret.status, 503);
  assert.deepEqual(await missingSecret.json(), { ok: false, error: "service_not_configured" });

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
