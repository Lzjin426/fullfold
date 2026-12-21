// Fullfold 意见反馈 Worker（Cloudflare 薄中转，无 D1、无飞书、无日志）。
//
// 路由：
//   POST /v1/feedback                 multipart 表单 → 校验 → 截图写 R2 → 私有仓库建 GitHub Issue，返回追踪 token
//   GET  /v1/feedback/:number         校验 X-Feedback-Token 后读取状态标签、受控截图与「回复：」官方回复
//   GET  /v1/feedback/images/:key     从 R2 读取截图：支持追踪 token + 编号归属校验，或 Issue 正文单图签名
//
// 隐私：不写 console 日志；不持久化 IP；限流只用单向指纹在 isolate 内存中计数。
// 密钥：GITHUB_TOKEN / GITHUB_FEEDBACK_REPO / FEEDBACK_TOKEN_SECRET 走 Worker Secret 或部署变量，
// 绝不进客户端或仓库；R2 桶保持私有，不暴露公开子域直链。

import {
  DEFAULT_STATUS_LABEL,
  IMAGE_MARKER_END,
  IMAGE_MARKER_START,
  KIND_LABELS,
  MAX_REQUEST_BYTES,
  READ_RATE_LIMIT,
  SUBMIT_RATE_LIMIT,
  TRACKING_TOKEN_HEADER,
} from "./constants.ts";
import {
  createGithubIssue,
  fetchGithubComments,
  fetchGithubIssue,
} from "./github.ts";
import { createMemoryRateLimiter, fingerprint } from "./rate_limit.ts";
import {
  deriveImageToken,
  deriveTrackingToken,
  tokenEquals,
} from "./token.ts";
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
  secret: string;
}

function readConfig(env: Env): FeedbackConfig | null {
  const token = (env.GITHUB_TOKEN ?? "").trim();
  const repo = (env.GITHUB_FEEDBACK_REPO ?? "").trim();
  const secret = (env.FEEDBACK_TOKEN_SECRET ?? "").trim();
  if (
    !token
    || !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)
    || secret.length < 16
  ) {
    return null;
  }
  return { token, repo, secret };
}

function trackingTokenFromRequest(request: Request): string {
  return (request.headers.get(TRACKING_TOKEN_HEADER) ?? "").trim();
}

async function trackingTokenValid(
  config: FeedbackConfig,
  number: number,
  provided: string,
): Promise<boolean> {
  if (!provided) return false;
  const expected = await deriveTrackingToken(config.secret, number);
  return tokenEquals(provided, expected);
}

/** 客户端「我的反馈」用图片路径：相对 Worker 同源，附带编号用于归属校验，token 走请求头。 */
function clientImagePath(key: string, number: number): string {
  return `/v1/feedback/images/${key}?n=${number}`;
}

/** Issue 正文图片链接：单图签名 capability，R2 桶保持私有，不暴露公开子域直链。 */
async function signedIssueImageUrl(
  origin: string,
  secret: string,
  key: string,
): Promise<string> {
  const sig = await deriveImageToken(secret, key);
  return `${origin}/v1/feedback/images/${key}?sig=${sig}`;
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

/** 中和 GitHub 提及，避免用户描述触发任意 @ 通知。 */
function neutralizeMentions(raw: string): string {
  return raw.replace(/@(?=[A-Za-z0-9_./-])/g, "@\u200b");
}

/** 中和用户文本里的 HTML 注释标记，防止伪造 Worker 受控截图段。 */
function neutralizeControlledMarkers(raw: string): string {
  return raw.replace(/<!--/g, "&lt;!--");
}

function buildIssueTitle(description: string): string {
  const first = description
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0) ?? "用户反馈";
  const collapsed = neutralizeMentions(first.replace(/\s+/g, " "));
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
  const description = neutralizeMentions(neutralizeControlledMarkers(value.description));
  lines.push("### 问题描述", "", description, "");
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

/** 流式读取请求体并在超限时立即取消，返回完整字节或错误标识。 */
async function readBoundedBody(
  request: Request,
  maxBytes: number,
): Promise<Uint8Array | "too_large" | "invalid"> {
  const body = request.body;
  if (!body) return new Uint8Array(0);
  const reader = body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value || value.byteLength === 0) continue;
      total += value.byteLength;
      if (total > maxBytes) {
        try {
          await reader.cancel();
        } catch {
          // 取消失败不影响返回 413。
        }
        return "too_large";
      }
      chunks.push(value);
    }
  } catch {
    return "invalid";
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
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

  const contentType = request.headers.get("content-type") ?? "";
  let form: FormData;
  const lengthHeader = request.headers.get("content-length");
  if (lengthHeader !== null) {
    const declared = Number(lengthHeader);
    if (!Number.isFinite(declared) || declared < 0) {
      return errorResponse(400, "invalid_body");
    }
    if (declared > MAX_REQUEST_BYTES) {
      return errorResponse(413, "payload_too_large");
    }
    if (!contentType.toLowerCase().startsWith("multipart/form-data")) {
      return errorResponse(400, "invalid_body");
    }
    try {
      form = await request.formData();
    } catch {
      return errorResponse(400, "invalid_body");
    }
  } else {
    if (!contentType.toLowerCase().startsWith("multipart/form-data")) {
      return errorResponse(400, "invalid_body");
    }
    // chunked / 无 Content-Length：解析前流式读取并硬性截断，避免无限内存占用。
    const bounded = await readBoundedBody(request, MAX_REQUEST_BYTES);
    if (bounded === "too_large") return errorResponse(413, "payload_too_large");
    if (bounded === "invalid") return errorResponse(400, "invalid_body");
    try {
      form = await new Request("https://feedback.invalid/v1/feedback", {
        method: "POST",
        headers: { "content-type": contentType },
        body: bounded,
      }).formData();
    } catch {
      return errorResponse(400, "invalid_body");
    }
  }
  const checked = await validateCreateForm(form);
  if (!checked.ok) return errorResponse(400, checked.error);
  const value = checked.value;

  if (value.screenshots.length > 0 && !env.SCREENSHOTS) {
    return errorResponse(503, "screenshot_storage_not_configured");
  }

  const origin = new URL(request.url).origin;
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
    issueImageUrls.push(await signedIssueImageUrl(origin, config.secret, key));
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

  const number = created.value.number;
  const token = await deriveTrackingToken(config.secret, number);
  return jsonResponse(201, {
    ok: true,
    number,
    tracking_id: String(number),
    token,
    images: uploadedKeys.map((key) => clientImagePath(key, number)),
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
  // 连续编号不是凭据：缺失/错误 token 一律 404，且在访问 GitHub 前拒绝，避免枚举编号存在性。
  if (!await trackingTokenValid(config, number, trackingTokenFromRequest(request))) {
    return errorResponse(404, "not_found", { "cache-control": "no-store" });
  }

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
  const keys = extractImageKeys(issue.body, { workerOrigin: origin });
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
      images: keys.map((key) => clientImagePath(key, number)),
      replies,
    },
    { "cache-control": "no-store" },
  );
}

async function handleImage(
  request: Request,
  env: Env,
  runtime: Runtime,
  url: URL,
  key: string,
): Promise<Response> {
  const limited = enforceRateLimit(request, runtime, "image", READ_RATE_LIMIT);
  if (limited) return limited;
  if (!isAllowedImageKey(key)) return errorResponse(400, "invalid_image_key");
  const config = readConfig(env);
  if (!config) return errorResponse(503, "service_not_configured");
  if (!env.SCREENSHOTS) return errorResponse(503, "screenshot_storage_not_configured");

  const signature = (url.searchParams.get("sig") ?? "").trim();
  if (signature.length > 0) {
    // Issue 正文 / 维护者查看用的单图 capability 签名。
    const expected = await deriveImageToken(config.secret, key);
    if (!tokenEquals(signature, expected)) {
      return errorResponse(404, "not_found", { "cache-control": "no-store" });
    }
  } else {
    // 客户端「我的反馈」：追踪 token + 编号，并核对该 key 确实属于该 Issue 正文（防止跨条取图）。
    const issueNumber = parseIssueNumber(url.searchParams.get("n") ?? "");
    if (
      issueNumber === null
      || !await trackingTokenValid(config, issueNumber, trackingTokenFromRequest(request))
    ) {
      return errorResponse(404, "not_found", { "cache-control": "no-store" });
    }
    const issueResult = await fetchGithubIssue(runtime, config.repo, config.token, issueNumber);
    if (!issueResult.ok) {
      if (issueResult.status === 404) return errorResponse(404, "not_found");
      return errorResponse(502, "github_error");
    }
    const origin = new URL(request.url).origin;
    const keys = extractImageKeys(issueResult.value.body, { workerOrigin: origin });
    if (!keys.includes(key)) {
      return errorResponse(404, "not_found", { "cache-control": "no-store" });
    }
  }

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
      "cache-control": "private, max-age=31536000, immutable",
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
    return handleImage(request, env, runtime, url, key);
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
