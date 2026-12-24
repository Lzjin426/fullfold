// 手机只读凭据 qm_：随机 32 字节 base64url，服务端只存 SHA-256；默认拒绝白名单。
import { MOBILE_SPEC } from "./constants.js";
import { base64UrlEncode, randomBytes } from "./auth.js";

const TOKEN_FORMAT_RE = new RegExp(MOBILE_SPEC.token_format);
const TOKEN_ID_FORMAT_RE = new RegExp(MOBILE_SPEC.token_id_format);
export const MAX_MOBILE_LABEL_LENGTH = 64;

export function generateMobileToken() {
  return MOBILE_SPEC.token_prefix + base64UrlEncode(randomBytes(MOBILE_SPEC.token_bytes));
}

export function generateMobileTokenId() {
  return MOBILE_SPEC.token_id_prefix + base64UrlEncode(randomBytes(MOBILE_SPEC.token_id_bytes));
}

export function isMobileTokenFormat(value) {
  return typeof value === "string" && TOKEN_FORMAT_RE.test(value);
}

export function isMobileTokenIdFormat(value) {
  return typeof value === "string" && TOKEN_ID_FORMAT_RE.test(value);
}

export function isMobileToken(value) {
  return typeof value === "string" && value.startsWith(MOBILE_SPEC.token_prefix);
}

// 白名单只认精确只读语义：除下列路由/方法外，qm_ 一律 403 forbidden_readonly。
export function isMobileReadonlyAllowed(method, path, objectRouteRe) {
  if (method === "GET" && path === "/v1/health") return true;
  if (method === "GET" && path === "/v1/catalog") return true;
  if (method === "GET" && path === "/v1/head") return true;
  if (method === "GET" && path === "/v1/library") return true;
  if ((method === "GET" || method === "HEAD") && objectRouteRe.test(path)) return true;
  return false;
}
