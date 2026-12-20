// Fullfold 意见反馈 Worker（Cloudflare 薄中转，无 D1、无飞书、无日志）。
//
// 路由：
//   POST /v1/feedback                 multipart 表单 → 校验 → 截图写 R2 → 私有仓库建 GitHub Issue
//   GET  /v1/feedback/:number         按 Issue 编号读取状态标签、受控截图与「回复：」官方回复
//   GET  /v1/feedback/images/:key     从 R2 读取截图（App 的「我的反馈」经 Worker 取图）
//
// 隐私：不写 console 日志；不持久化 IP；限流只用单向指纹在 isolate 内存中计数。
// 密钥：GITHUB_TOKEN / GITHUB_FEEDBACK_REPO 走 Worker Secret 或部署变量，绝不进客户端或仓库。

import {
  DEFAULT_STATUS_LABEL,
  IMAGE_MARKER_END,
  IMAGE_MARKER_START,
  KIND_LABELS,
  MAX_REQUEST_BYTES,
  READ_RATE_LIMIT,
  SUBMIT_RATE_LIMIT,
} from "./constants.ts";
import {
  createGithubIssue,
  fetchGithubComments,
  fetchGithubIssue,
} from "./github.ts";
import { createMemoryRateLimiter, fingerprint } from "./rate_limit.ts";
import type { Env, ExecutionContext, Runtime } from "./types.ts";
import {
  contentTypeForKey,
  extractImageKeys,
  extractOfficialReply,
  isAllowedImageKey,
  statusFromLabels,
  statusLabel,
  validateCreateForm,
} from "./validate.ts";

function defaultRuntime(): Runtime {
  return {
    fetchImpl: (input, init) => fetch(input, init),
    now: () => new Date(),
    randomId: () => crypto.randomUUID(),
    rateLimiter: createMemoryRateLimiter(),
  };
}

// 默认 Runtime 必须跨请求复用（保证限流器内存状态持续生效）；测试传入自己的 Runtime。
const SHARED_RUNTIME: Runtime = defaultRuntime();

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

function errorResponse(
  status: number,
  error: string,
  extraHeaders: Record<string, string> = {},
): Response {
  return jsonResponse(status, { ok: false, error }, extraHeaders);
}

interface FeedbackConfig {
  token: string;
  repo: string;
}

function readConfig(env: Env): FeedbackConfig | null {
  const token = (env.GITHUB_TOKEN ?? "").trim();
  const repo = (env.GITHUB_FEEDBACK_REPO ?? "").trim();
  if (!token || !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) return null;
  return { token, repo };
}

function clientFingerprint(request: Request): string {
  const forwarded = (request.headers.get("X-Forwarded-For") ?? "").split(",")[0]?.trim() ?? "";
  const raw = (request.headers.get("CF-Connecting-IP") ?? forwarded ?? "").trim();
  // 只把单向指纹交给限流桶，原始 IP 不进入任何数据结构或响应。
  return fingerprint(raw || "anonymous");
}

function enforceRateLimit(
  request: Request,
  runtime: Runtime,
  bucket: string,
  config: { limit: number; windowSeconds: number },
): Response | null {
  const key = `${bucket}:${clientFingerprint(request)}`;
  const result = runtime.rateLimiter.check(
    key,
    config.limit,
    config.windowSeconds,
    runtime.now().getTime(),
  );
  if (result.allowed) return null;
  return errorResponse(429, "rate_limited", {
    "Retry-After": String(result.retryAfterSeconds),
  });
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function buildIssueTitle(description: string): string {
  const first = description
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0) ?? "用户反馈";
  const collapsed = first.replace(/\s+/g, " ");
  const chars = Array.from(collapsed);
  return chars.length > 72 ? `${chars.slice(0, 71).join("")}…` : collapsed;
}

function buildIssueBody(
  value: {
    kind: string;
    description: string;
    appVersion: string | null;
    osVersion: string | null;
    diagnostics: string | null;
  },
  imageUrls: string[],
): string {
  const lines: string[] = [];
  lines.push(`**反馈类型**：${KIND_LABELS[value.kind] ?? value.kind}`, "");
  lines.push("### 问题描述", "", value.description, "");
  const diagnostics: string[] = [];
  if (value.appVersion) diagnostics.push(`- 软件版本：${value.appVersion}`);
  if (value.osVersion) diagnostics.push(`- 系统版本：${value.osVersion}`);
  if (diagnostics.length > 0) {
    lines.push("### 诊断信息", "", ...diagnostics, "");
  }
  if (value.diagnostics && value.diagnostics.trim().length > 0) {
    lines.push(
      "<details>",
      "<summary>脱敏日志</summary>",
      "",
      "<pre>",
      escapeHtml(value.diagnostics),
      "</pre>",
      "</details>",
      "",
    );
  }
  if (imageUrls.length > 0) {
    lines.push("### 截图", "", IMAGE_MARKER_START);
    imageUrls.forEach((url, index) => {
      lines.push(`![截图 ${index + 1}](${url})`);
    });
    lines.push(IMAGE_MARKER_END, "");
  }
  return `${lines.join("\n").trimEnd()}\n`;
}

async function deleteScreenshots(env: Env, keys: string[]): Promise<void> {
  if (!env.SCREENSHOTS) return;
  for (const key of keys) {
    try {
      await env.SCREENSHOTS.delete(key);
    } catch {
      // 回滚删除尽力而为，不覆盖主错误。
    }
  }
}

async function handleCreate(
  request: Request,
  env: Env,
  runtime: Runtime,
): Promise<Response> {
  const config = readConfig(env);
  if (!config) return errorResponse(503, "service_not_configured");
  const limited = enforceRateLimit(request, runtime, "submit", SUBMIT_RATE_LIMIT);
  if (limited) return limited;

  const lengthHeader = request.headers.get("content-length");
  if (lengthHeader !== null) {
    const declared = Number(lengthHeader);
    if (Number.isFinite(declared) && declared > MAX_REQUEST_BYTES) {
      return errorResponse(413, "payload_too_large");
    }
  }

  let form: FormData;
  try {
    form = await request.formData();
  } catch {
    return errorResponse(400, "invalid_body");
  }
  const checked = await validateCreateForm(form);
  if (!checked.ok) return errorResponse(400, checked.error);
  const value = checked.value;

  if (value.screenshots.length > 0 && !env.SCREENSHOTS) {
    return errorResponse(503, "screenshot_storage_not_configured");
  }

  const origin = new URL(request.url).origin;
  const publicBase = (env.R2_PUBLIC_BASE ?? "").trim().replace(/\/+$/, "");
  const uploadedKeys: string[] = [];
  const issueImageUrls: string[] = [];
  for (const shot of value.screenshots) {
    const key = `${runtime.randomId()}.${shot.extension}`;
    if (!isAllowedImageKey(key)) return errorResponse(500, "storage_error");
    try {
      await env.SCREENSHOTS!.put(key, shot.bytes, {
        httpMetadata: { contentType: shot.contentType },
      });
    } catch {
      await deleteScreenshots(env, uploadedKeys);
      return errorResponse(502, "screenshot_storage_error");
    }
    uploadedKeys.push(key);
    issueImageUrls.push(publicBase ? `${publicBase}/${key}` : `${origin}/v1/feedback/images/${key}`);
  }

  const created = await createGithubIssue(runtime, config.repo, config.token, {
    title: buildIssueTitle(value.description),
    body: buildIssueBody(value, issueImageUrls),
    labels: [DEFAULT_STATUS_LABEL],
  });
  if (!created.ok) {
    await deleteScreenshots(env, uploadedKeys);
    return errorResponse(502, "github_error");
  }

  return jsonResponse(201, {
    ok: true,
    number: created.value.number,
    tracking_id: String(created.value.number),
    images: uploadedKeys.map((key) => `/v1/feedback/images/${key}`),
  });
}

function parseIssueNumber(raw: string): number | null {
  if (!/^[1-9]\d{0,9}$/.test(raw)) return null;
  const value = Number(raw);
  return Number.isSafeInteger(value) && value > 0 ? value : null;
}

async function handleStatus(
  request: Request,
  env: Env,
  runtime: Runtime,
  number: number,
): Promise<Response> {
  const config = readConfig(env);
  if (!config) return errorResponse(503, "service_not_configured");
  const limited = enforceRateLimit(request, runtime, "read", READ_RATE_LIMIT);
  if (limited) return limited;

  const issueResult = await fetchGithubIssue(runtime, config.repo, config.token, number);
  if (!issueResult.ok) {
    if (issueResult.status === 404) return errorResponse(404, "not_found");
    return errorResponse(502, "github_error");
  }
  const commentsResult = await fetchGithubComments(runtime, config.repo, config.token, number);
  if (!commentsResult.ok) {
    if (commentsResult.status === 404) return errorResponse(404, "not_found");
    return errorResponse(502, "github_error");
  }

  const issue = issueResult.value;
  const origin = new URL(request.url).origin;
  const publicBase = (env.R2_PUBLIC_BASE ?? "").trim().replace(/\/+$/, "");
  const keys = extractImageKeys(issue.body, { publicBase, workerOrigin: origin });
  const replies: Array<{ body: string; created_at: string | null }> = [];
  for (const comment of commentsResult.value) {
    const reply = extractOfficialReply(comment.body);
    if (reply !== null) replies.push({ body: reply, created_at: comment.created_at });
  }
  const status = statusFromLabels(issue.labels);
  return jsonResponse(
    200,
    {
      ok: true,
      number: issue.number,
      status,
      status_label: statusLabel(status),
      title: issue.title,
      created_at: issue.created_at,
      images: keys.map((key) => `/v1/feedback/images/${key}`),
      replies,
    },
    { "cache-control": "no-store" },
  );
}

async function handleImage(
  request: Request,
  env: Env,
  runtime: Runtime,
  key: string,
): Promise<Response> {
  const limited = enforceRateLimit(request, runtime, "image", READ_RATE_LIMIT);
  if (limited) return limited;
  if (!isAllowedImageKey(key)) return errorResponse(400, "invalid_image_key");
  if (!env.SCREENSHOTS) return errorResponse(503, "screenshot_storage_not_configured");

  let object;
  try {
    object = await env.SCREENSHOTS.get(key);
  } catch {
    return errorResponse(500, "storage_error");
  }
  if (!object || object.body === null) return errorResponse(404, "not_found");
  const contentType = object.httpMetadata?.contentType ?? contentTypeForKey(key);
  return new Response(object.body as BodyInit, {
    status: 200,
    headers: {
      "content-type": contentType,
      "cache-control": "public, max-age=31536000, immutable",
      "X-Content-Type-Options": "nosniff",
    },
  });
}

export async function handleRequest(
  request: Request,
  env: Env,
  _ctx: ExecutionContext,
  runtime: Runtime = SHARED_RUNTIME,
): Promise<Response> {
  const url = new URL(request.url);
  if (url.pathname === "/v1/feedback") {
    if (request.method !== "POST") {
      return errorResponse(405, "method_not_allowed", { Allow: "POST" });
    }
    return handleCreate(request, env, runtime);
  }
  const imagePrefix = "/v1/feedback/images/";
  if (url.pathname.startsWith(imagePrefix)) {
    if (request.method !== "GET") {
      return errorResponse(405, "method_not_allowed", { Allow: "GET" });
    }
    let key: string;
    try {
      key = decodeURIComponent(url.pathname.slice(imagePrefix.length));
    } catch {
      return errorResponse(400, "invalid_image_key");
    }
    return handleImage(request, env, runtime, key);
  }
  const statusMatch = /^\/v1\/feedback\/([^/]+)$/.exec(url.pathname);
  if (statusMatch) {
    if (request.method !== "GET") {
      return errorResponse(405, "method_not_allowed", { Allow: "GET" });
    }
    const number = parseIssueNumber(statusMatch[1]);
    if (number === null) return errorResponse(400, "invalid_issue_number");
    return handleStatus(request, env, runtime, number);
  }
  return errorResponse(404, "not_found");
}

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return handleRequest(request, env, ctx);
  },
};
