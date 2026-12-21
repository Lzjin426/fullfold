export interface R2ObjectBodyLike {
  body: ReadableStream | ArrayBuffer | Uint8Array | string | null;
  httpMetadata?: { contentType?: string };
  size?: number;
}

export interface R2BucketLike {
  put(
    key: string,
    value: ArrayBuffer | Uint8Array,
    options?: { httpMetadata?: { contentType?: string } },
  ): Promise<unknown>;
  get(key: string): Promise<R2ObjectBodyLike | null>;
  delete(key: string | string[]): Promise<void>;
}

export interface RateLimitResult {
  allowed: boolean;
  retryAfterSeconds: number;
}

export interface RateLimiterLike {
  check(
    key: string,
    limit: number,
    windowSeconds: number,
    nowMs: number,
  ): RateLimitResult;
}

export interface Env {
  /** GitHub 细粒度令牌：仅私有反馈仓库 Issues 读写权限。只通过 `wrangler secret put` 配置。 */
  GITHUB_TOKEN?: string;
  /** 私有反馈仓库，格式 `owner/repo`。 */
  GITHUB_FEEDBACK_REPO?: string;
  /** 反馈追踪/图片 capability 签名密钥（至少 16 字符，推荐 32 字节随机值）。只通过 Secret 配置。 */
  FEEDBACK_TOKEN_SECRET?: string;
  /** R2 桶绑定（`wrangler.toml` 的 `[[r2_buckets]]`）；桶保持私有，不配置公开子域。 */
  SCREENSHOTS?: R2BucketLike;
}

export interface ExecutionContext {
  waitUntil(promise: Promise<unknown>): void;
}

export interface Runtime {
  fetchImpl: (input: string, init?: RequestInit) => Promise<Response>;
  now: () => Date;
  randomId: () => string;
  rateLimiter: RateLimiterLike;
}
