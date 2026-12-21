import {
  IMAGE_KEY_RE,
  IMAGE_MARKER_END,
  IMAGE_MARKER_START,
  INTERNAL_PREFIXES,
  KIND_VALUES,
  MAX_DESCRIPTION_CHARS,
  MAX_SCREENSHOTS,
  MAX_SCREENSHOT_BYTES,
  REPLY_PREFIXES,
  TRUSTED_REPLY_ASSOCIATIONS,
} from "./constants.ts";

export interface ImageInfo {
  contentType: string;
  extension: "png" | "jpg" | "webp" | "gif";
}

export interface ValidatedScreenshot {
  bytes: Uint8Array;
  contentType: string;
  extension: ImageInfo["extension"];
}

export interface ValidatedFeedback {
  kind: string;
  description: string;
  appVersion: string | null;
  osVersion: string | null;
  screenshots: ValidatedScreenshot[];
}

export type ValidateResult =
  | { ok: true; value: ValidatedFeedback }
  | { ok: false; error: string };

export type FeedbackStatus = "received" | "investigating" | "fixed" | "wontfix";

const ALLOWED_FIELDS = new Set([
  "kind",
  "description",
  "app_version",
  "os_version",
  // 旧客户端可能仍发送 diagnostics：白名单放行后直接忽略，不解析、不入 Issue。
  "diagnostics",
  "screenshots",
]);

function startsWithBytes(bytes: Uint8Array, prefix: number[]): boolean {
  if (bytes.length < prefix.length) return false;
  return prefix.every((value, index) => bytes[index] === value);
}

/** 以真实文件头识别图片格式，不信任客户端声明的 MIME 或文件名。 */
export function sniffImage(bytes: Uint8Array): ImageInfo | null {
  if (startsWithBytes(bytes, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) {
    return { contentType: "image/png", extension: "png" };
  }
  if (startsWithBytes(bytes, [0xff, 0xd8, 0xff])) {
    return { contentType: "image/jpeg", extension: "jpg" };
  }
  if (
    bytes.length >= 6 &&
    bytes[0] === 0x47 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) &&
    bytes[5] === 0x61
  ) {
    return { contentType: "image/gif", extension: "gif" };
  }
  if (
    bytes.length >= 12 &&
    startsWithBytes(bytes, [0x52, 0x49, 0x46, 0x46]) &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return { contentType: "image/webp", extension: "webp" };
  }
  return null;
}

export function contentTypeForKey(key: string): string {
  if (key.endsWith(".png")) return "image/png";
  if (key.endsWith(".jpg")) return "image/jpeg";
  if (key.endsWith(".webp")) return "image/webp";
  return "image/gif";
}

export function isAllowedImageKey(key: string): boolean {
  return IMAGE_KEY_RE.test(key);
}

function singleStringField(form: FormData, name: string): { ok: true; value: string | null } | { ok: false; error: string } {
  const values = form.getAll(name);
  if (values.length === 0) return { ok: true, value: null };
  if (values.length > 1) return { ok: false, error: `duplicate_field:${name}` };
  const value = values[0];
  if (typeof value !== "string") return { ok: false, error: `invalid_field:${name}` };
  return { ok: true, value };
}

function cleanInlineText(raw: string, maxChars: number, field: string): { ok: true; value: string | null } | { ok: false; error: string } {
  const value = raw.trim();
  if (value.length === 0) return { ok: true, value: null };
  if (Array.from(value).length > maxChars) return { ok: false, error: `${field}_too_long` };
  if (/[\u0000-\u001f\u007f]/.test(value)) return { ok: false, error: `invalid_${field}` };
  return { ok: true, value };
}

/** 校验 multipart 表单：字段白名单、必填描述、最多 3 张截图、大小与真实格式。 */
export async function validateCreateForm(form: FormData): Promise<ValidateResult> {
  for (const key of form.keys()) {
    if (!ALLOWED_FIELDS.has(key)) return { ok: false, error: `unknown_field:${key}` };
  }

  const kindResult = singleStringField(form, "kind");
  if (!kindResult.ok) return kindResult;
  const kind = (kindResult.value ?? "").trim();
  if (!(KIND_VALUES as readonly string[]).includes(kind)) {
    return { ok: false, error: "invalid_kind" };
  }

  const descriptionResult = singleStringField(form, "description");
  if (!descriptionResult.ok) return descriptionResult;
  const description = (descriptionResult.value ?? "").replace(/\r\n?/g, "\n").trim();
  if (description.length === 0) {
    return { ok: false, error: "empty_description" };
  }
  if (Array.from(description).length > MAX_DESCRIPTION_CHARS) {
    return { ok: false, error: "description_too_long" };
  }

  const appVersionResult = singleStringField(form, "app_version");
  if (!appVersionResult.ok) return appVersionResult;
  const osVersionResult = singleStringField(form, "os_version");
  if (!osVersionResult.ok) return osVersionResult;
  const appVersion = appVersionResult.value === null
    ? { ok: true as const, value: null }
    : cleanInlineText(appVersionResult.value, 120, "app_version");
  if (!appVersion.ok) return appVersion;
  const osVersion = osVersionResult.value === null
    ? { ok: true as const, value: null }
    : cleanInlineText(osVersionResult.value, 160, "os_version");
  if (!osVersion.ok) return osVersion;

  // diagnostics 为已废弃的旧客户端字段：安全接受但完全忽略，绝不进入校验结果或 Issue。
  const screenshotEntries = form.getAll("screenshots");
  const screenshots: ValidatedScreenshot[] = [];
  if (screenshotEntries.length > MAX_SCREENSHOTS) {
    return { ok: false, error: "too_many_screenshots" };
  }
  for (const entry of screenshotEntries) {
    if (typeof entry === "string") {
      return { ok: false, error: "invalid_screenshot" };
    }
    if (entry.size <= 0) return { ok: false, error: "invalid_screenshot" };
    if (entry.size > MAX_SCREENSHOT_BYTES) {
      return { ok: false, error: "screenshot_too_large" };
    }
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await entry.arrayBuffer());
    } catch {
      return { ok: false, error: "invalid_screenshot" };
    }
    if (bytes.length === 0) return { ok: false, error: "invalid_screenshot" };
    if (bytes.length > MAX_SCREENSHOT_BYTES) {
      return { ok: false, error: "screenshot_too_large" };
    }
    const info = sniffImage(bytes);
    if (!info) return { ok: false, error: "invalid_screenshot_type" };
    screenshots.push({ bytes, contentType: info.contentType, extension: info.extension });
  }

  return {
    ok: true,
    value: {
      kind,
      description,
      appVersion: appVersion.value,
      osVersion: osVersion.value,
      screenshots,
    },
  };
}

/** GitHub Issue 标签 → 客户端状态；未知/缺失标签按「已收到」处理。 */
export function statusFromLabels(labels: string[]): FeedbackStatus {
  const set = new Set(labels.map((label) => label.trim()));
  if (set.has("已修复")) return "fixed";
  if (set.has("暂不计划")) return "wontfix";
  if (set.has("排查中")) return "investigating";
  return "received";
}

export function statusLabel(status: FeedbackStatus): string {
  switch (status) {
    case "investigating":
      return "排查中";
    case "fixed":
      return "已修复";
    case "wontfix":
      return "暂不计划";
    default:
      return "已收到";
  }
}

/** 仓主 / 非 bot 维护者评论可自动作为官方回复；普通用户、未知身份与 bot 一律忽略。 */
export function isTrustedReplyAuthor(
  authorAssociation: string | null | undefined,
  userType: string | null | undefined,
): boolean {
  const association = (authorAssociation ?? "").trim().toUpperCase();
  if (!(TRUSTED_REPLY_ASSOCIATIONS as readonly string[]).includes(association)) {
    return false;
  }
  return (userType ?? "").trim().toLowerCase() !== "bot";
}

function startsWithInternalMarker(text: string): boolean {
  return INTERNAL_PREFIXES.some((prefix) => text.startsWith(prefix));
}

/**
 * 从 Issue 评论提取用户可见的官方回复正文：
 * - 内部备忘标记（`[内部]` / `内部：` / `内部:`）完全隐藏，即使带旧回复前缀；
 * - 仅仓主 / 非 bot 维护者评论同步；旧 `回复：` / `回复:` 前缀剥离一个并保留其余正文；
 * - 空评论、普通用户、未知身份与 bot 忽略。
 */
export function extractOfficialReply(
  body: string,
  authorAssociation: string | null | undefined,
  userType: string | null | undefined,
): string | null {
  const trimmed = body.trim();
  if (trimmed.length === 0) return null;
  if (startsWithInternalMarker(trimmed)) return null;
  let content = trimmed;
  for (const prefix of REPLY_PREFIXES) {
    if (content.startsWith(prefix)) {
      content = content.slice(prefix.length).trim();
      break;
    }
  }
  if (content.length === 0) return null;
  if (startsWithInternalMarker(content)) return null;
  if (!isTrustedReplyAuthor(authorAssociation, userType)) return null;
  return content;
}

/**
 * 从 Issue 正文最后一个受控标记段里提取 Worker 图片代理 URL 对应的 R2 key。
 * URL 可带 `?sig=...` 查询串；只认可配置的 Worker origin，拒绝外链。
 */
export function extractImageKeys(
  body: string,
  options: { workerOrigin: string },
): string[] {
  const start = body.lastIndexOf(IMAGE_MARKER_START);
  if (start < 0) return [];
  const sectionStart = start + IMAGE_MARKER_START.length;
  const end = body.indexOf(IMAGE_MARKER_END, sectionStart);
  if (end < 0 || end <= start) return [];
  const section = body.slice(sectionStart, end);
  const workerPrefix = `${options.workerOrigin.replace(/\/+$/, "")}/v1/feedback/images/`;
  const keys: string[] = [];
  const pattern = /!\[[^\]]*\]\(([^)\s]+)\)/g;
  let match: RegExpExecArray | null = pattern.exec(section);
  while (match !== null) {
    const url = match[1];
    let key: string | null = null;
    if (url.startsWith(workerPrefix)) {
      key = url.slice(workerPrefix.length);
      const cut = key.search(/[?#]/);
      if (cut >= 0) key = key.slice(0, cut);
    }
    if (key && isAllowedImageKey(key) && !keys.includes(key)) keys.push(key);
    match = pattern.exec(section);
  }
  return keys;
}
