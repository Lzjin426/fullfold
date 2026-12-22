/**
 * 给不可控的外部异步调用（chrome.runtime.sendMessage / executeScript 等）加硬超时。
 *
 * 超时后返回 `{ timedOut: true }`，调用方可以收口界面/回包；原始 Promise 后续的
 * resolve/reject 会被 Promise.race 消费，不会产生未捕获拒绝或泄漏定时器。
 */
export type HardTimeoutResult<T> = { timedOut: false; value: T } | { timedOut: true };

export async function withHardTimeout<T>(
  start: () => Promise<T>,
  timeoutMs: number,
): Promise<HardTimeoutResult<T>> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const timeout = new Promise<HardTimeoutResult<T>>((resolve) => {
      timer = setTimeout(() => resolve({ timedOut: true }), timeoutMs);
    });
    const call = Promise.resolve()
      .then(start)
      .then((value): HardTimeoutResult<T> => ({ timedOut: false, value }));
    return await Promise.race([call, timeout]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}
