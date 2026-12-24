// 固定错误码与紧凑 JSON 响应。错误体只含协议固定字段，不携带内部原因、密钥或配对码。
import { ERROR_SPEC } from "./constants.js";

const JSON_HEADERS = {
  "content-type": "application/json; charset=utf-8",
  "cache-control": "no-store",
  "x-content-type-options": "nosniff",
};

export function jsonResponse(status, body, extraHeaders = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { ...JSON_HEADERS, ...extraHeaders },
  });
}

export function errorResponse(code, options = {}) {
  const spec = ERROR_SPEC[code] ?? ERROR_SPEC.storage_error;
  const safeCode = ERROR_SPEC[code] ? code : "storage_error";
  const error = { code: safeCode, message: spec.message };
  const headers = {};
  if (typeof options.retryAfterMs === "number" && Number.isFinite(options.retryAfterMs)) {
    const ms = Math.max(1, Math.ceil(options.retryAfterMs));
    error.retry_after_ms = ms;
    headers["retry-after"] = String(Math.max(1, Math.ceil(ms / 1000)));
  }
  const payload = { error };
  if (Object.prototype.hasOwnProperty.call(options, "current")) {
    payload.current = options.current ?? null;
  }
  if (Object.prototype.hasOwnProperty.call(options, "etag")) {
    payload.etag = options.etag ?? null;
  }
  return jsonResponse(spec.status, payload, headers);
}
