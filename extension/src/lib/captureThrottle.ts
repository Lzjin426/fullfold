/**
 * captureVisibleTab 节流与限频重试（纯逻辑，便于单测）。
 *
 * Chrome 对 `captureVisibleTab` 有 `MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND` 限频（2 次/秒）。
 * 区域截图保证任意两次捕获发起间隔 ≥ 550ms，并在命中限频错误时做有界退避重试。
 */

/** 两次截图请求的最小发起间隔（ms），高于 Chrome 2 次/秒的配额余量。 */
export const CAPTURE_MIN_INTERVAL_MS = 550;

/** 命中限频错误后的退避序列：最多重试 2 次（第 3 次失败即放弃）。 */
export const CAPTURE_RETRY_DELAYS_MS = [650, 1300] as const;

export interface CaptureAttemptResult {
  ok: boolean;
  dataUrl?: string;
  error?: string;
  /** 后台给出的结构化失败原因（无 activeTab 授权、标签页切换、浏览器不支持等）。 */
  code?: string;
}

export type CaptureFailureKind =
  | 'rate-limit'
  | 'permission'
  | 'context'
  | 'port-closed'
  | 'inactive-tab'
  | 'tab-switched'
  | 'viewport-changed'
  | 'unsupported'
  | 'unknown';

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


/** 把后台/浏览器错误归类，供页面内浮层给出真实可执行的下一步，避免一律误报“请置于前台”。 */
export function classifyCaptureError(error: unknown, code?: unknown): CaptureFailureKind {
  if (typeof code === 'string' && code.trim()) {
    const c = code.trim().toLowerCase();
    if (c === 'rate-limit') return 'rate-limit';
    if (c === 'permission' || c === 'active-tab-required' || c === 'permission-required') return 'permission';
    if (c === 'context' || c === 'context-invalidated') return 'context';
    if (c === 'port-closed' || c === 'message-port-closed' || c === 'channel-closed') return 'port-closed';
    if (c === 'inactive-tab' || c === 'tab-not-active') return 'inactive-tab';
    if (c === 'tab-switched' || c === 'url-changed') return 'tab-switched';
    if (c === 'viewport-changed') return 'viewport-changed';
    if (c === 'unsupported') return 'unsupported';
  }
  const message = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
  const text = message.trim();
  if (!text) return 'unknown';
  if (isCaptureRateLimitError(text)) return 'rate-limit';
  if (/extension context invalidated|context invalidated/i.test(text)) {
    return 'context';
  }
  if (
    /receiving end does not exist|could not establish connection|message port closed|message channel closed|back\/forward cache/i.test(
      text,
    )
  ) {
    // 异步消息口/监听端没有应答不等于扩展刚更新；不要误报成“插件更新/重载”。
    return 'port-closed';
  }
  if (
    /activeTab|<all_urls>|permission is required|permissions? (?:is |are )?required|cannot access contents of the page|missing host permission|not allowed to (?:capture|access)/i.test(
      text,
    )
  ) {
    return 'permission';
  }
  if (
    /tab must be active|must be active|tab is not active|no active tab|no active window|no current window|failed to capture.*(?:active|focused)|window.*(?:not focused|minimized)/i.test(
      text,
    )
  ) {
    return 'inactive-tab';
  }
  if (/tab changed|url changed|switched/i.test(text)) return 'tab-switched';
  if (/not supported|unsupported|not available/i.test(text)) return 'unsupported';
  return 'unknown';
}
