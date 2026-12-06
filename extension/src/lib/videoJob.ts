/**
 * 视频保存任务：在 offscreen 文档里执行「浏览器内下载 → 整段上传本地桥」。
 * 放在 offscreen 是为了弹窗关闭或 Service Worker 回收都不打断任务，且 1GB Blob 不必经过消息传递。
 */
import { sendVideoCapture } from './bridge';
import { DIAG_EVENTS, type DiagLogger } from './diagLog';
import type { CaptureReport } from './types';
import { downloadErrorHint, errorText, formatBytes } from './video';
import { downloadVideo, VideoDownloadError } from './videoDownload';

export type VideoJobPhase = 'queued' | 'downloading' | 'uploading' | 'done' | 'error';

/** 弹窗/右键菜单发起的保存请求 */
export interface VideoSaveRequest {
  videoUrl: string;
  pageUrl: string;
  pageTitle: string;
  tags?: string[];
  folders?: string[];
}

/** background 对保存请求的应答 */
export type VideoSaveResponse = { ok: true; jobIds: string[] } | { ok: false; message: string };

/** 交给 offscreen 执行的完整任务（含桥端口与令牌） */
export interface VideoJob extends VideoSaveRequest {
  id: string;
  port: number;
  token: string;
}

export interface VideoJobState {
  id: string;
  videoUrl: string;
  pageTitle: string;
  phase: VideoJobPhase;
  received: number;
  /** 0 表示未知 */
  total: number;
  message: string;
  updatedAt: number;
  report?: CaptureReport;
  /** background 为该任务安装的 DNR Referer 规则 ID */
  ruleId?: number;
}

export const VIDEO_JOBS_KEY = 'Fullfold.videoJobs';
export const MAX_TRACKED_JOBS = 10;

/** runtime 消息类型 */
export const VIDEO_MSG = {
  save: 'video-save',
  run: 'video-run',
  update: 'video-job-update',
} as const;

/** 把 storage 里读出的原始值规整成任务列表 */
export function parseJobStates(raw: unknown): VideoJobState[] {
  return Array.isArray(raw) ? (raw as VideoJobState[]) : [];
}

export function isTerminalPhase(phase: VideoJobPhase): boolean {
  return phase === 'done' || phase === 'error';
}

export function initialJobState(job: { id: string; videoUrl: string; pageTitle: string }, ruleId?: number): VideoJobState {
  return {
    id: job.id,
    videoUrl: job.videoUrl,
    pageTitle: job.pageTitle,
    phase: 'queued',
    received: 0,
    total: 0,
    message: '排队中…',
    updatedAt: Date.now(),
    ruleId,
  };
}

/**
 * 超出 max 时从最旧的开始只丢弃已结束的任务；进行中的任务一律保留，
 * 否则其 ruleId 丢失，结束时无法移除对应的 DNR 规则。
 */
function trimFinishedJobs(list: VideoJobState[], max: number): VideoJobState[] {
  let excess = list.length - max;
  if (excess <= 0) return list;
  return list.filter((item) => {
    const droppable = excess > 0 && isTerminalPhase(item.phase);
    if (droppable) excess -= 1;
    return !droppable;
  });
}

/** 按 id 更新或追加任务状态（保留 background 记录的 ruleId），已结束的任务只保留最近若干条，总数尽量不超过 MAX_TRACKED_JOBS */
export function upsertJobState(list: VideoJobState[], state: VideoJobState, max: number = MAX_TRACKED_JOBS): VideoJobState[] {
  const index = list.findIndex((item) => item.id === state.id);
  if (index < 0) return trimFinishedJobs([...list, state], max);
  const next = [...list];
  next[index] = { ...list[index], ...state, ruleId: state.ruleId ?? list[index].ruleId };
  return trimFinishedJobs(next, max);
}

export function describeReport(report: CaptureReport): { ok: boolean; text: string } {
  if (report.accepted > 0) return { ok: true, text: '已保存视频' };
  if (report.duplicates > 0) return { ok: true, text: '视频已存在（重复）' };
  const reason = report.failed[0]?.reason;
  return { ok: false, text: reason ? `保存视频失败：${reason}` : '保存视频失败' };
}

export function jobProgressText(state: VideoJobState): string {
  if (state.phase !== 'downloading') return state.message;
  if (state.total > 0) {
    const percent = Math.min(100, Math.floor((state.received / state.total) * 100));
    return `下载中 ${percent}%（${formatBytes(state.received)} / ${formatBytes(state.total)}）`;
  }
  return `下载中 ${formatBytes(state.received)}`;
}

export interface RunVideoJobDeps {
  fetchImpl?: typeof fetch;
  logger: DiagLogger;
  onUpdate: (state: VideoJobState) => void;
  progressIntervalMs?: number;
}

export async function runVideoJob(job: VideoJob, deps: RunVideoJobDeps): Promise<VideoJobState> {
  const { logger } = deps;
  let state = initialJobState(job);
  const update = (patch: Partial<VideoJobState>): VideoJobState => {
    state = { ...state, ...patch, updatedAt: Date.now() };
    deps.onUpdate(state);
    return state;
  };

  update({ phase: 'downloading', message: '下载中…' });
  logger.info(DIAG_EVENTS.downloadStart, { jobId: job.id, url: job.videoUrl, pageUrl: job.pageUrl });

  let downloaded;
  try {
    downloaded = await downloadVideo(job.videoUrl, {
      fetchImpl: deps.fetchImpl,
      progressIntervalMs: deps.progressIntervalMs,
      onProgress: (received, total) => update({ received, total }),
    });
  } catch (error) {
    return update({ phase: 'error', message: logDownloadFailure(job, error, logger) });
  }
  logger.info(DIAG_EVENTS.downloadDone, {
    jobId: job.id,
    url: job.videoUrl,
    bytes: downloaded.bytes,
    ms: downloaded.ms,
    mime: downloaded.mime,
  });

  update({
    phase: 'uploading',
    received: downloaded.bytes,
    total: downloaded.bytes,
    message: `上传中…（${formatBytes(downloaded.bytes)}）`,
  });
  logger.info(DIAG_EVENTS.uploadStart, { jobId: job.id, bytes: downloaded.bytes, port: job.port });
  const started = Date.now();
  const result = await sendVideoCapture(job.port, job.token, downloaded.blob, {
    page_url: job.pageUrl,
    page_title: job.pageTitle,
    video_url: job.videoUrl,
    ...(job.tags && job.tags.length > 0 ? { tags: job.tags } : {}),
    ...(job.folders && job.folders.length > 0 ? { folders: job.folders } : {}),
  }, downloaded.mime);

  if (!result.ok) {
    logger.error(DIAG_EVENTS.uploadFail, {
      jobId: job.id,
      status: result.httpStatus ?? null,
      error: result.bridgeError ?? result.code,
      message: result.message,
    });
    return update({ phase: 'error', message: result.message });
  }

  const summary = describeReport(result.report);
  logger.info(DIAG_EVENTS.uploadDone, {
    jobId: job.id,
    ms: Date.now() - started,
    accepted: result.report.accepted,
    duplicates: result.report.duplicates,
    failed: result.report.failed.length,
    items: result.report.items,
  });
  return update({
    phase: summary.ok ? 'done' : 'error',
    message: summary.text,
    report: result.report,
  });
}

function errorDetailOf(info: VideoDownloadError['info']): string {
  if (info.kind === 'network') return info.message;
  if (info.kind === 'not_video') return info.contentType;
  return '';
}

function logDownloadFailure(job: VideoJob, error: unknown, logger: DiagLogger): string {
  if (!(error instanceof VideoDownloadError)) {
    const message = errorText(error);
    logger.error(DIAG_EVENTS.downloadFail, { jobId: job.id, url: job.videoUrl, error: message });
    return `视频下载失败：${message}`;
  }
  const info = error.info;
  if (info.kind === 'too_large') {
    logger.error(DIAG_EVENTS.tooLarge, { jobId: job.id, url: job.videoUrl, bytes: info.bytes });
    return error.message;
  }
  logger.error(DIAG_EVENTS.downloadFail, {
    jobId: job.id,
    url: job.videoUrl,
    kind: info.kind,
    status: info.kind === 'http' ? info.status : null,
    error: errorDetailOf(info),
    hint: downloadErrorHint(info),
  });
  return error.message;
}
