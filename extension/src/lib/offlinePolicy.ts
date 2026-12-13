/**
 * 离线策略是纯函数：桌面端未开 / 未选库 / 5xx 原地保留；请求格式错误等不可恢复项
 * 才移入可见失败列表。回归背景：旧实现会静默丢掉 4xx 与超出 20 条的最旧记录。
 */

export function isRetryLater(code: string): boolean {
  return (
    code === 'not_running' ||
    code === 'network_error' ||
    code === 'no_library' ||
    code === 'unavailable' ||
    code === 'server_error'
  );
}

/** 不可恢复：保留元数据进失败列表，等用户手动重存，绝不悄悄消失。 */
export function isPermanentFailure(code: string): boolean {
  return !isRetryLater(code) && code !== 'unauthorized';
}
