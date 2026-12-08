import {
  downloadErrorMessage,
  errorText,
  guessVideoMime,
  MAX_VIDEO_BYTES,
  type DownloadErrorInfo,
} from './video';

export class VideoDownloadError extends Error {
  readonly info: DownloadErrorInfo;

  constructor(info: DownloadErrorInfo) {
    super(downloadErrorMessage(info));
    this.name = 'VideoDownloadError';
    this.info = info;
  }
}

export interface DownloadVideoOptions {
  fetchImpl?: typeof fetch;
  maxBytes?: number;
  /** total 为 0 表示服务器未给 Content-Length */
  onProgress?: (received: number, total: number) => void;
  /** 进度回调最小间隔，默认 500ms */
  progressIntervalMs?: number;
  /** 两次收到数据之间的最长等待，默认 60s */
  idleTimeoutMs?: number;
}

export interface DownloadedVideo {
  blob: Blob;
  mime: string;
  bytes: number;
  ms: number;
}

/** 累积到这么多字节就先合成一个中间 Blob，避免大视频时 chunk 数组与最终 Blob 双份常驻内存 */
const FLUSH_BYTES = 32 * 1024 * 1024;

/**
 * 在浏览器上下文内（携带 Cookie，Referer 由 DNR 会话规则设置）下载视频，流式读取以汇报进度并检查 1GB 上限。
 */
export async function downloadVideo(url: string, options: DownloadVideoOptions = {}): Promise<DownloadedVideo> {
  const fetchImpl = options.fetchImpl ?? fetch;
  const maxBytes = options.maxBytes ?? MAX_VIDEO_BYTES;
  const progressIntervalMs = options.progressIntervalMs ?? 500;
  const idleTimeoutMs = options.idleTimeoutMs ?? 60_000;
  const started = Date.now();

  const controller = new AbortController();
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  const armIdleTimer = (): void => {
    if (idleTimer !== undefined) clearTimeout(idleTimer);
    idleTimer = setTimeout(() => controller.abort(new Error(`超过 ${idleTimeoutMs / 1000} 秒未收到数据`)), idleTimeoutMs);
  };

  try {
    armIdleTimer();
    let res: Response;
    try {
      res = await fetchImpl(url, { credentials: 'include', signal: controller.signal });
    } catch (error) {
      throw new VideoDownloadError({ kind: 'network', message: errorText(error) });
    }
    if (!res.ok) throw new VideoDownloadError({ kind: 'http', status: res.status });

    const contentType = res.headers.get('content-type') || '';
    const mime = guessVideoMime(url, contentType);
    if (!mime) {
      await res.body?.cancel().catch(() => {});
      throw new VideoDownloadError({ kind: 'not_video', contentType: contentType.split(';')[0].trim() });
    }

    const total = Number(res.headers.get('content-length') || 0);
    const declaredTooLarge = Number.isFinite(total) && total > maxBytes;
    if (declaredTooLarge) {
      await res.body?.cancel().catch(() => {});
      throw new VideoDownloadError({ kind: 'too_large', bytes: total });
    }

    const reportTotal = Number.isFinite(total) ? total : 0;
    const blob = await readBody(res, mime, maxBytes, progressIntervalMs, armIdleTimer, (received) =>
      options.onProgress?.(received, reportTotal),
    );
    if (blob.size === 0) throw new VideoDownloadError({ kind: 'empty' });
    return { blob, mime, bytes: blob.size, ms: Date.now() - started };
  } catch (error) {
    if (error instanceof VideoDownloadError) throw error;
    throw new VideoDownloadError({ kind: 'network', message: errorText(error) });
  } finally {
    if (idleTimer !== undefined) clearTimeout(idleTimer);
  }
}

async function readBody(
  res: Response,
  mime: string,
  maxBytes: number,
  progressIntervalMs: number,
  onData: () => void,
  onProgress: (received: number) => void,
): Promise<Blob> {
  if (!res.body) {
    const buffer = await res.arrayBuffer();
    if (buffer.byteLength > maxBytes) {
      throw new VideoDownloadError({ kind: 'too_large', bytes: buffer.byteLength });
    }
    return new Blob([buffer], { type: mime });
  }

  const reader = res.body.getReader();
  const parts: Blob[] = [];
  let pending: Uint8Array[] = [];
  let pendingBytes = 0;
  let received = 0;
  let lastReport = 0;

  const flush = (): void => {
    if (pending.length === 0) return;
    parts.push(new Blob(pending as BlobPart[]));
    pending = [];
    pendingBytes = 0;
  };

  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (!value) continue;
    onData();
    received += value.byteLength;
    if (received > maxBytes) {
      await reader.cancel().catch(() => {});
      throw new VideoDownloadError({ kind: 'too_large', bytes: received });
    }
    pending.push(value);
    pendingBytes += value.byteLength;
    if (pendingBytes >= FLUSH_BYTES) flush();
    const now = Date.now();
    if (now - lastReport >= progressIntervalMs) {
      lastReport = now;
      onProgress(received);
    }
  }
  flush();
  onProgress(received);
  return new Blob(parts, { type: mime });
}
