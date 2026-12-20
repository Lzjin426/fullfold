import type { RateLimiterLike, RateLimitResult } from "./types.ts";

/** 单向指纹：仅用于内存限流桶 key，绝不保存或返回原始 IP。 */
export function fingerprint(value: string): string {
  let hash = 0xcbf29ce484222325n;
  const prime = 0x100000001b3n;
  const mask = 0xffffffffffffffffn;
  for (const byte of new TextEncoder().encode(value)) {
    hash ^= BigInt(byte);
    hash = (hash * prime) & mask;
  }
  return hash.toString(16).padStart(16, "0");
}

/** 每个 isolate 一份的滑动窗口限流器；测试可注入独立实例避免互相污染。 */
export function createMemoryRateLimiter(): RateLimiterLike {
  const hits = new Map<string, number[]>();
  return {
    check(key: string, limit: number, windowSeconds: number, nowMs: number): RateLimitResult {
      const windowMs = windowSeconds * 1000;
      const cutoff = nowMs - windowMs;
      const existing = (hits.get(key) ?? []).filter((at) => at > cutoff);
      if (existing.length >= limit) {
        const oldest = existing[0] ?? nowMs;
        hits.set(key, existing);
        return {
          allowed: false,
          retryAfterSeconds: Math.max(1, Math.ceil((oldest + windowMs - nowMs) / 1000)),
        };
      }
      existing.push(nowMs);
      hits.set(key, existing);
      // 防止长期运行时 Map 无限增长：超过阈值顺手清理过期桶。
      if (hits.size > 4096) {
        for (const [bucket, timestamps] of hits) {
          const fresh = timestamps.filter((at) => at > cutoff);
          if (fresh.length === 0) hits.delete(bucket);
          else hits.set(bucket, fresh);
        }
      }
      return { allowed: true, retryAfterSeconds: 0 };
    },
  };
}
