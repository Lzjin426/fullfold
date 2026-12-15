/**
 * captureVisibleTab 节流与限频重试（纯逻辑，便于单测）。
 *
 * Chrome 对 `captureVisibleTab` 有 `MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND` 限频（2 次/秒）。
 * 整页长截图必须保证任意两次捕获发起间隔 ≥ 550ms，并在命中限频错误时做有界退避重试。
 */

/** 两次截图请求的最小发起间隔（ms），高于 Chrome 2 次/秒的配额余量。 */
export const CAPTURE_MIN_INTERVAL_MS = 550;

/** 命中限频错误后的退避序列：最多重试 2 次（第 3 次失败即放弃）。 */
export const CAPTURE_RETRY_DELAYS_MS = [650, 1300] as const;

export interface CaptureAttemptResult {
  ok: boolean;
  dataUrl?: string;
  error?: string;
}

export interface CaptureThrottleState {
  /** 上一次捕获请求发起的时间戳（ms）。 */
  lastCaptureAt: number;
}

/** 距离下一次允许发起捕获还需等待多久（ms）。 */
export function captureWaitMs(
  lastCaptureAt: number,
  now: number,
  minIntervalMs: number = CAPTURE_MIN_INTERVAL_MS,
): number {
  if (!Number.isFinite(lastCaptureAt) || lastCaptureAt <= 0) return 0;
  return Math.max(0, Math.ceil(lastCaptureAt + Math.max(0, minIntervalMs) - now));
}

/** 识别 Chrome captureVisibleTab 的限频错误文案。 */
export function isCaptureRateLimitError(message: unknown): boolean {
  if (typeof message !== 'string' || !message.trim()) return false;
  return (
    /MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND/i.test(message) ||
    /captureVisibleTab/i.test(message) && /(quota|rate|too (?:many|quick)|exceed)/i.test(message)
  );
}

/** 下一次重试等待时长；非限频或超过最大重试次数时返回 null。 */
export function nextCaptureRetryDelay(
  error: unknown,
  retryIndex: number,
  delays: readonly number[] = CAPTURE_RETRY_DELAYS_MS,
): number | null {
  if (!isCaptureRateLimitError(error)) return null;
  if (!Number.isInteger(retryIndex) || retryIndex < 0 || retryIndex >= delays.length) return null;
  return delays[retryIndex] ?? null;
}

export interface CaptureThrottleOptions {
  request: () => Promise<CaptureAttemptResult>;
  /** 可注入的时钟与休眠（单测用假时钟）。 */
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
  state?: CaptureThrottleState;
  minIntervalMs?: number;
  retryDelaysMs?: readonly number[];
}

const defaultSleep = (ms: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, ms));

/**
 * 带最小间隔与限频重试的捕获执行器：
 * - 每次真正调用 request 前，确保距上一次发起 ≥ minIntervalMs；
 * - 命中限频错误时按 retryDelaysMs 退避重试（默认最多 2 次），其它错误立即返回。
 */
export async function captureWithThrottle(
  options: CaptureThrottleOptions,
): Promise<CaptureAttemptResult> {
  const sleep = options.sleep ?? defaultSleep;
  const now = options.now ?? Date.now;
  const minIntervalMs = options.minIntervalMs ?? CAPTURE_MIN_INTERVAL_MS;
  const retryDelays = options.retryDelaysMs ?? CAPTURE_RETRY_DELAYS_MS;
  const state = options.state ?? { lastCaptureAt: 0 };
  let retryIndex = 0;

  for (;;) {
    const wait = captureWaitMs(state.lastCaptureAt, now(), minIntervalMs);
    if (wait > 0) await sleep(wait);
    state.lastCaptureAt = now();
    let result: CaptureAttemptResult;
    try {
      result = await options.request();
    } catch (error) {
      result = { ok: false, error: error instanceof Error ? error.message : String(error) };
    }
    if (result.ok && result.dataUrl) return result;
    const delay = nextCaptureRetryDelay(result.error, retryIndex, retryDelays);
    if (delay === null) return result;
    retryIndex += 1;
    await sleep(delay);
  }
}
