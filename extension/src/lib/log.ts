/**
 * 轻量运行日志：只在控制台留 warn/error，不写 chrome.storage、不暴露诊断 UI。
 * 纯逻辑模块通过注入 logger 保持可测试；默认实现可替换为 no-op。
 */
export interface DiagLogger {
  info(event: string, data?: Record<string, unknown>): void;
  warn(event: string, data?: Record<string, unknown>): void;
  error(event: string, data?: Record<string, unknown>): void;
}

export const DIAG_EVENTS = {
  admin: 'admin',
  articleVideoDispatched: 'article-video-dispatched',
  articleVideoFailed: 'article-video-failed',
  articleVideoSkipped: 'article-video-skipped',
  downloadDone: 'download-done',
  downloadFail: 'download-fail',
  downloadStart: 'download-start',
  filtered: 'filtered',
  jobDispatched: 'job-dispatched',
  jobRejected: 'job-rejected',
  merged: 'merged',
  noVideo: 'no-video',
  protocolTooLow: 'protocol-too-low',
  scanFailed: 'scan-failed',
  scanFrame: 'scan-frame',
  sniffHit: 'sniff-hit',
  tooLarge: 'too-large',
  uploadDone: 'upload-done',
  uploadFail: 'upload-fail',
  uploadStart: 'upload-start',
  xVideoResolved: 'x-video-resolved',
  xVideoUnavailable: 'x-video-unavailable',
} as const;

export const backgroundDiag: DiagLogger = {
  info: () => {},
  warn: (event, data) => console.warn(`[fullfold] ${event}`, data ?? ''),
  error: (event, data) => console.error(`[fullfold] ${event}`, data ?? ''),
};

export const silentDiag: DiagLogger = {
  info: () => {},
  warn: () => {},
  error: () => {},
};
