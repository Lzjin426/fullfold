// 反馈追踪/图片 capability token：服务器 secret 的 HMAC-SHA256 截断（128-bit），
// 不落盘、不建表；客户端本地保存追踪 token，Issue 正文只含单图签名 URL。

const encoder = new TextEncoder();

async function hmacHex(secret: string, message: string): Promise<string> {
  const key = await crypto.subtle.importKey(
    "raw",
    encoder.encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const signature = await crypto.subtle.sign("HMAC", key, encoder.encode(message));
  const bytes = new Uint8Array(signature).slice(0, 16);
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** 连续 Issue 编号 → 不可猜测的追踪能力 token（128-bit HMAC）。 */
export function deriveTrackingToken(secret: string, number: number): Promise<string> {
  return hmacHex(secret, `fullfold-feedback:v1:tracking:${number}`);
}

/** 单个 R2 图片 key → 可放在 Issue 正文/GitHub camo 的只读图片 capability token。 */
export function deriveImageToken(secret: string, key: string): Promise<string> {
  return hmacHex(secret, `fullfold-feedback:v1:image:${key}`);
}

/** 常量时间比较，避免 token 猜测计时侧信道。 */
export function tokenEquals(provided: string, expected: string): boolean {
  if (provided.length === 0 || provided.length !== expected.length) return false;
  let diff = 0;
  for (let index = 0; index < expected.length; index += 1) {
    diff |= provided.charCodeAt(index) ^ expected.charCodeAt(index);
  }
  return diff === 0;
}
