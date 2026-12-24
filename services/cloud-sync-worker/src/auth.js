// 连接密钥 / 配对码 / 哈希 / 恒定时间比较 / Basic & Bearer 解析。
// qk_ 由 SETUP_TOKEN 与随机 account_id 经 HKDF-SHA256 派生，服务端只持久化 SHA-256 哈希，
// 因此 /v1/setup 与 /v1/pair 可在不落明文的前提下返回同一个 qk_。
import { PAIRING_SPEC } from "./constants.js";

const encoder = new TextEncoder();

export function asUint8Array(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  throw new TypeError("expected binary data");
}

export function hexEncode(bytes) {
  const data = asUint8Array(bytes);
  let out = "";
  for (let i = 0; i < data.length; i += 1) {
    out += data[i].toString(16).padStart(2, "0");
  }
  return out;
}

export function base64UrlEncode(bytes) {
  const data = asUint8Array(bytes);
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  let out = "";
  for (let i = 0; i < data.length; i += 3) {
    const a = data[i];
    const b = i + 1 < data.length ? data[i + 1] : 0;
    const c = i + 2 < data.length ? data[i + 2] : 0;
    out += alphabet[a >> 2];
    out += alphabet[((a & 3) << 4) | (b >> 4)];
    if (i + 1 < data.length) out += alphabet[((b & 15) << 2) | (c >> 6)];
    if (i + 2 < data.length) out += alphabet[c & 63];
  }
  return out;
}

export function randomBytes(length) {
  const out = new Uint8Array(length);
  crypto.getRandomValues(out);
  return out;
}

export async function sha256Hex(input) {
  const bytes = typeof input === "string" ? encoder.encode(input) : asUint8Array(input);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return hexEncode(new Uint8Array(digest));
}

export function constantTimeEqual(left, right) {
  if (typeof left !== "string" || typeof right !== "string") return false;
  const a = encoder.encode(left);
  const b = encoder.encode(right);
  const max = Math.max(a.length, b.length);
  let diff = a.length ^ b.length;
  for (let i = 0; i < max; i += 1) {
    diff |= (a[i] ?? 0) ^ (b[i] ?? 0);
  }
  return diff === 0;
}

export function parseAuthorizationHeader(header) {
  if (typeof header !== "string") return null;
  const text = header.trim();
  if (!text) return null;
  const space = text.search(/\s/);
  if (space <= 0) return null;
  const scheme = text.slice(0, space).toLowerCase();
  const value = text.slice(space + 1).trim();
  if (!value || /\s/.test(value)) return null;
  if (scheme === "bearer") return { scheme: "bearer", token: value };
  if (scheme === "basic") {
    let decoded;
    try {
      decoded = atob(value);
    } catch {
      return null;
    }
    const colon = decoded.indexOf(":");
    if (colon < 0) return { scheme: "basic", username: decoded, password: "" };
    return {
      scheme: "basic",
      username: decoded.slice(0, colon),
      password: decoded.slice(colon + 1),
    };
  }
  return null;
}

export function parseBearerToken(header) {
  const parsed = parseAuthorizationHeader(header);
  return parsed && parsed.scheme === "bearer" ? parsed.token : null;
}

export function generateAccountId() {
  return "acct_" + base64UrlEncode(randomBytes(16));
}

export function generateLibraryId() {
  return "lib_" + base64UrlEncode(randomBytes(16));
}

export function generatePairingCode() {
  return PAIRING_SPEC.pairing_code_prefix + base64UrlEncode(
    randomBytes(PAIRING_SPEC.pairing_code_random_bytes),
  );
}

export function isPairingCodeFormat(value) {
  return typeof value === "string"
    && /^qp_[A-Za-z0-9_-]{16,128}$/.test(value);
}

export async function deriveConnectionKey(setupToken, accountId) {
  if (typeof setupToken !== "string" || setupToken.length === 0) {
    throw new TypeError("missing setup token");
  }
  if (typeof accountId !== "string" || accountId.length === 0) {
    throw new TypeError("missing account id");
  }
  const material = await crypto.subtle.importKey(
    "raw",
    encoder.encode(setupToken),
    "HKDF",
    false,
    ["deriveBits"],
  );
  const bits = await crypto.subtle.deriveBits(
    {
      name: "HKDF",
      hash: "SHA-256",
      salt: encoder.encode("fullfold-sync/qk-derive/v1"),
      info: encoder.encode(accountId),
    },
    material,
    256,
  );
  return PAIRING_SPEC.connection_key_prefix + base64UrlEncode(new Uint8Array(bits));
}
