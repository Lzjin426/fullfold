/**
 * 诊断日志：同时写 console 与 chrome.storage.local 环形缓冲（最新 200 条），
 * 弹窗「复制诊断日志」把缓冲区导出到剪贴板，用于排查视频抓取问题。
 *
 * 写入方式：
 * - background：直接写 storage（同一上下文内经 promise 链串行化，避免并发追加互相覆盖）；
 * - popup / offscreen：通过 runtime 消息转交 background 统一写入，失败时退回直接写。
 */

export type DiagLevel = 'info' | 'warn' | 'error';

export interface DiagEntry {
  time: string;
  level: DiagLevel;
  event: string;
  details: Record<string, unknown>;
}

export const DIAG_LOG_KEY = 'Fullfold.diagLog';
export const DIAG_MAX_ENTRIES = 200;
export const DIAG_URL_MAX = 160;
export const DIAG_MESSAGE_TYPE = 'diag-log';

export const DIAG_EVENTS = {
  sniffHit: 'sniff.hit',
  scanFrame: 'scan.frame',
  scanFailed: 'scan.failed',
  merged: 'discover.merged',
  noVideo: 'discover.no_video',
  filtered: 'discover.filtered',
  downloadStart: 'download.start',
  downloadDone: 'download.done',
  downloadFail: 'download.fail',
  tooLarge: 'download.too_large',
  uploadStart: 'upload.start',
  uploadDone: 'upload.done',
  uploadFail: 'upload.fail',
  protocolTooLow: 'bridge.protocol_too_low',
  jobRejected: 'job.rejected',
  jobDispatched: 'job.dispatched',
  articleVideoSkipped: 'article_video.skipped',
  articleVideoFailed: 'article_video.failed',
  articleVideoDispatched: 'article_video.dispatched',
  xVideoResolved: 'x_video.resolved',
  xVideoUnavailable: 'x_video.unavailable',
} as const;

const HTTP_LIKE = /^https?:/i;

/**
 * 去掉查询串与 hash（签名如 auth_key 常放在查询串里，不论长短都不能进日志）：
 * http(s) 取 origin + pathname（顺带去掉 userinfo），有查询串时追加 `?…`；其他协议按字面切掉 `?` / `#` 之后的部分。
 */
function stripQuery(url: string): string {
  if (HTTP_LIKE.test(url)) {
    try {
      const parsed = new URL(url);
      const base = `${parsed.origin}${parsed.pathname}`;
      return parsed.search ? `${base}?…` : base;
    } catch {
      // 无法解析时退回字面切分
    }
  }
  const noHash = url.split('#', 1)[0]!;
  const queryIndex = noHash.indexOf('?');
  if (queryIndex < 0) return noHash;
  return `${noHash.slice(0, queryIndex)}?…`;
}

/** 日志用 URL：先去掉查询串，再按长度截断 */
export function truncateUrl(url: string, max: number = DIAG_URL_MAX): string {
  const stripped = stripQuery(url);
  if (stripped.length <= max) return stripped;
  return `${stripped.slice(0, Math.max(0, max - 1))}…`;
}

const URL_LIKE = /^(https?|blob|data|chrome-extension):/i;
const MAX_ARRAY_ITEMS = 20;

function sanitizeValue(value: unknown, depth: number): unknown {
  if (typeof value === 'string') {
    return URL_LIKE.test(value) ? truncateUrl(value) : value.slice(0, 500);
  }
  if (depth <= 0 || value === null || typeof value !== 'object') return value;
  if (Array.isArray(value)) {
    return value.slice(0, MAX_ARRAY_ITEMS).map((item) => sanitizeValue(item, depth - 1));
  }
  const out: Record<string, unknown> = {};
  for (const [key, inner] of Object.entries(value as Record<string, unknown>)) {
    out[key] = sanitizeValue(inner, depth - 1);
  }
  return out;
}

export function sanitizeDetails(details: Record<string, unknown>): Record<string, unknown> {
  return sanitizeValue(details, 3) as Record<string, unknown>;
}

export function appendToRing(entries: DiagEntry[], entry: DiagEntry, max: number = DIAG_MAX_ENTRIES): DiagEntry[] {
  return [...entries, entry].slice(-max);
}

export function makeEntry(
  level: DiagLevel,
  event: string,
  details: Record<string, unknown> = {},
  now: Date = new Date(),
): DiagEntry {
  return { time: now.toISOString(), level, event, details: sanitizeDetails(details) };
}

export function isDiagEntry(value: unknown): value is DiagEntry {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.time === 'string' && typeof v.level === 'string' && typeof v.event === 'string';
}

export function formatDiagLog(entries: DiagEntry[]): string {
  return entries
    .map((e) => `${e.time} ${e.level.toUpperCase()} ${e.event} ${JSON.stringify(e.details)}`)
    .join('\n');
}

export interface DiagStore {
  load(): Promise<DiagEntry[]>;
  save(entries: DiagEntry[]): Promise<void>;
}

export interface DiagSink {
  write(entry: DiagEntry): Promise<void>;
}

/** 基于存储的写入端：读-改-写经 promise 链串行化 */
export function storeSink(store: DiagStore, max: number = DIAG_MAX_ENTRIES): DiagSink {
  let chain: Promise<void> = Promise.resolve();
  return {
    write(entry) {
      chain = chain
        .then(async () => {
          const entries = await store.load();
          await store.save(appendToRing(entries, entry, max));
        })
        .catch(() => {
          // 日志写入失败不能影响主流程
        });
      return chain;
    },
  };
}

export function chromeLocalDiagStore(): DiagStore {
  return {
    async load() {
      const data = await chrome.storage.local.get(DIAG_LOG_KEY);
      const raw: unknown = data[DIAG_LOG_KEY];
      return Array.isArray(raw) ? raw.filter(isDiagEntry) : [];
    },
    async save(entries) {
      await chrome.storage.local.set({ [DIAG_LOG_KEY]: entries });
    },
  };
}

/** 转交 background 写入；background 不可达时退回 fallback 直接写 */
export function relaySink(fallback: DiagSink | null): DiagSink {
  return {
    async write(entry) {
      try {
        await chrome.runtime.sendMessage({ type: DIAG_MESSAGE_TYPE, entry });
      } catch {
        await fallback?.write(entry);
      }
    },
  };
}

type ConsoleLike = Pick<Console, 'info' | 'warn' | 'error'>;

export interface DiagLogger {
  log(level: DiagLevel, event: string, details?: Record<string, unknown>): void;
  info(event: string, details?: Record<string, unknown>): void;
  warn(event: string, details?: Record<string, unknown>): void;
  error(event: string, details?: Record<string, unknown>): void;
  /** 等待此前所有写入完成 */
  flushed(): Promise<void>;
}

export function createDiagLogger(sink: DiagSink, out: ConsoleLike = console): DiagLogger {
  let pending: Promise<void> = Promise.resolve();
  const log = (level: DiagLevel, event: string, details: Record<string, unknown> = {}): void => {
    const entry = makeEntry(level, event, details);
    out[level](`[Fullfold] ${event}`, entry.details);
    const write = sink.write(entry).catch(() => {});
    pending = Promise.all([pending, write]).then(() => {});
  };
  return {
    log,
    info: (event, details) => log('info', event, details),
    warn: (event, details) => log('warn', event, details),
    error: (event, details) => log('error', event, details),
    flushed: () => pending,
  };
}

export async function loadDiagLog(): Promise<DiagEntry[]> {
  return chromeLocalDiagStore().load();
}
