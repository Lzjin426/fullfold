/**
 * 视频保存任务：在 offscreen 文档里执行「浏览器内下载 → 整段上传本地桥」。
 * 放在 offscreen 是为了弹窗关闭或 Service Worker 回收都不打断任务，且 1GB Blob 不必经过消息传递。
 *
 * 「保存整页」附带的视频分两步：先下载并暂存在 offscreen（phase = held），
 * 文章保存成功、拿到文章 ID 后再上传（commit）；文章没存成则丢弃（discard）。
 */
import { sendVideoCapture } from './bridge';
import { DIAG_EVENTS, type DiagLogger } from './log';
import type { CaptureReport } from './types';
import { downloadErrorHint, errorText, formatBytes, MAX_VIDEO_BYTES, type VideoMeta } from './video';
import { downloadVideo, VideoDownloadError, type DownloadedVideo } from './videoDownload';

export type VideoJobPhase = 'queued' | 'downloading' | 'held' | 'uploading' | 'done' | 'error' | 'cancelled';

/** 暂存任务没有下载成功、但不算失败的原因（文章照常保存，视频保留占位） */
export type VideoSkipReason = 'too_large' | 'over_budget';

/** 弹窗/右键菜单发起的保存请求 */
export interface VideoSaveRequest {
  videoUrl: string;
  pageUrl: string;
  pageTitle: string;
  tags?: string[];
  folders?: string[];
  /** 「保存整页」附带的视频：要附加进的文章条目 ID */
  attachTo?: string;
  /** 替换文章中第几个视频占位（从 0 起）；null / 缺省表示追加到文末 */
  slot?: number | null;
  /** 正文里显示的视频文件名 */
  name?: string;
}

/** background 对保存请求的应答 */
export type VideoSaveResponse = { ok: true; jobIds: string[] } | { ok: false; message: string };

/**
 * background 对「先下载并暂存」请求的应答：全部结束后才返回。
 * jobIds 是已暂存、可以提交的任务；skipped 是因体积超限而放弃的个数；
 * 任何一个视频下载失败则整体 ok = false，已暂存的也已丢弃。
 */
export type VideoPrefetchResponse =
  | { ok: true; jobIds: string[]; skipped: number }
  | { ok: false; message: string; /** true：任务已派发但下载失败（区别于未配对、桌面端未运行等） */ downloadFailed?: boolean };

/** 交给 offscreen 执行的完整任务（含桥端口与令牌） */
export interface VideoJob extends VideoSaveRequest {
  id: string;
  port: number;
  token: string;
  /** true：只下载并暂存，等 commit 再上传 */
  hold?: boolean;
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
  /** 桥返回的结构化错误码（如 video_capture_disabled），避免靠中文文案判断门控 */
  errorCode?: string;
  updatedAt: number;
  report?: CaptureReport;
  /** 附加进文章的视频任务：文章条目 ID（失败提示据此改为「1 个视频未保存」） */
  attachTo?: string;
  /** background 为该任务安装的 DNR Referer 规则 ID */
  ruleId?: number;
  /** 暂存任务（尚未提交上传）：结果由发起保存的流程统一提示，不单独弹通知 */
  hold?: boolean;
  skipReason?: VideoSkipReason;
}

export const VIDEO_JOBS_KEY = 'Fullfold.videoJobs';
export const MAX_TRACKED_JOBS = 10;

/** runtime 消息类型 */
export const VIDEO_MSG = {
  save: 'video-save',
  prefetch: 'video-prefetch',
  commit: 'video-commit',
  discard: 'video-discard',
  run: 'video-run',
  update: 'video-job-update',
} as const;

/** 把 storage 里读出的原始值规整成任务列表 */
export function parseJobStates(raw: unknown): VideoJobState[] {
  return Array.isArray(raw) ? (raw as VideoJobState[]) : [];
}

export function isTerminalPhase(phase: VideoJobPhase): boolean {
  return phase === 'done' || phase === 'error' || phase === 'cancelled';
}

export function initialJobState(
  job: { id: string; videoUrl: string; pageTitle: string; attachTo?: string; hold?: boolean },
  ruleId?: number,
): VideoJobState {
  return {
    ...(job.attachTo ? { attachTo: job.attachTo } : {}),
    ...(job.hold ? { hold: true } : {}),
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

interface JobTracker {
  current(): VideoJobState;
  update(patch: Partial<VideoJobState>): VideoJobState;
}

function trackJob(initial: VideoJobState, deps: RunVideoJobDeps): JobTracker {
  let state = initial;
  return {
    current: () => state,
    update: (patch) => {
      state = { ...state, ...patch, updatedAt: Date.now() };
      deps.onUpdate(state);
      return state;
    },
  };
}

/** 下载阶段；失败时任务已置为 error 并返回 null */
async function downloadPhase(job: VideoJob, deps: RunVideoJobDeps, tracker: JobTracker): Promise<DownloadedVideo | null> {
  const { logger } = deps;
  tracker.update({ phase: 'downloading', message: '下载中…' });
  logger.info(DIAG_EVENTS.downloadStart, { jobId: job.id, url: job.videoUrl, pageUrl: job.pageUrl });

  let downloaded: DownloadedVideo;
  try {
    downloaded = await downloadVideo(job.videoUrl, {
      fetchImpl: deps.fetchImpl,
      progressIntervalMs: deps.progressIntervalMs,
      onProgress: (received, total) => tracker.update({ received, total }),
    });
  } catch (error) {
    const isTooLarge = error instanceof VideoDownloadError && error.info.kind === 'too_large';
    tracker.update({
      phase: 'error',
      message: logDownloadFailure(job, error, logger),
      ...(isTooLarge ? { skipReason: 'too_large' as const } : {}),
    });
    return null;
  }
  logger.info(DIAG_EVENTS.downloadDone, {
    jobId: job.id,
    url: job.videoUrl,
    bytes: downloaded.bytes,
    ms: downloaded.ms,
    mime: downloaded.mime,
  });
  return downloaded;
}

async function uploadPhase(
  job: VideoJob,
  downloaded: DownloadedVideo,
  deps: RunVideoJobDeps,
  tracker: JobTracker,
): Promise<VideoJobState> {
  const { logger } = deps;
  tracker.update({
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
    ...attachMetaOf(job),
  }, downloaded.mime);

  if (!result.ok) {
    logger.error(DIAG_EVENTS.uploadFail, {
      jobId: job.id,
      status: result.httpStatus ?? null,
      error: result.bridgeError ?? result.code,
      message: result.message,
    });
    return tracker.update({
      phase: 'error',
      message: result.message,
      ...(result.code === 'video_capture_disabled' ? { errorCode: 'video_capture_disabled' } : {}),
    });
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
  return tracker.update({
    phase: summary.ok ? 'done' : 'error',
    message: summary.text,
    report: result.report,
  });
}

/** 下载后立即上传（「保存所选视频」、右键保存视频） */
export async function runVideoJob(job: VideoJob, deps: RunVideoJobDeps): Promise<VideoJobState> {
  const tracker = trackJob(initialJobState(job), deps);
  const downloaded = await downloadPhase(job, deps, tracker);
  if (!downloaded) return tracker.current();
  return uploadPhase(job, downloaded, deps, tracker);
}

export interface DownloadedVideoJob {
  /** 下载失败时为 error 状态；成功时仍是 downloading，由调用方决定暂存还是放弃 */
  state: VideoJobState;
  downloaded: DownloadedVideo | null;
}

/** 只下载、不上传：供「保存整页」先确认视频都能下到 */
export async function downloadVideoJob(job: VideoJob, deps: RunVideoJobDeps): Promise<DownloadedVideoJob> {
  const tracker = trackJob(initialJobState(job), deps);
  const downloaded = await downloadPhase(job, deps, tracker);
  return { state: tracker.current(), downloaded };
}

/** 上传已暂存的视频；job 此时应已带上 attachTo */
export async function uploadHeldVideoJob(
  job: VideoJob,
  downloaded: DownloadedVideo,
  heldState: VideoJobState,
  deps: RunVideoJobDeps,
): Promise<VideoJobState> {
  const committed: VideoJobState = { ...heldState, hold: false, ...(job.attachTo ? { attachTo: job.attachTo } : {}) };
  return uploadPhase(job, downloaded, deps, trackJob(committed, deps));
}

// ───────────────────────── 暂存（先下载、后提交） ─────────────────────────

/** 同时暂存的视频总量上限；超出的视频放弃暂存（文章照常保存，保留占位） */
export const MAX_HELD_VIDEO_BYTES = MAX_VIDEO_BYTES;
/** 暂存后这么久还没等到提交或丢弃就自动释放，避免流程中断后 Blob 常驻内存 */
export const HELD_VIDEO_TTL_MS = 10 * 60 * 1000;

export function cancelJobState(state: VideoJobState, message: string, skipReason?: VideoSkipReason): VideoJobState {
  return { ...state, phase: 'cancelled', message, updatedAt: Date.now(), ...(skipReason ? { skipReason } : {}) };
}

export interface HeldVideo<T> {
  state: VideoJobState;
  bytes: number;
  payload: T;
}

export interface HeldVideoStore<T> {
  /** 暂存下载好的视频；任务已被取消或总量超限时不暂存，返回 cancelled 状态 */
  hold(id: string, state: VideoJobState, bytes: number, payload: T): VideoJobState;
  /** 取出并移除（提交上传时用） */
  take(id: string): HeldVideo<T> | undefined;
  /** 丢弃：已暂存的返回 cancelled 状态；还没下完的记下来，等它下完或开始时再放弃 */
  discard(id: string): VideoJobState | undefined;
  /** 任务开始前查询是否已被取消（查询后即清除标记） */
  takeCancellation(id: string): boolean;
}

export interface HeldVideoStoreOptions {
  maxBytes?: number;
  ttlMs?: number;
  /** 暂存超时自动释放时回调（状态已是 cancelled） */
  onExpire(state: VideoJobState): void;
}

export function createHeldVideoStore<T>(options: HeldVideoStoreOptions): HeldVideoStore<T> {
  const maxBytes = options.maxBytes ?? MAX_HELD_VIDEO_BYTES;
  const ttlMs = options.ttlMs ?? HELD_VIDEO_TTL_MS;
  const entries = new Map<string, HeldVideo<T> & { timer: ReturnType<typeof setTimeout> }>();
  const cancelled = new Set<string>();
  let heldBytes = 0;

  const remove = (id: string): HeldVideo<T> | undefined => {
    const entry = entries.get(id);
    if (!entry) return undefined;
    clearTimeout(entry.timer);
    entries.delete(id);
    heldBytes -= entry.bytes;
    return { state: entry.state, bytes: entry.bytes, payload: entry.payload };
  };

  return {
    hold(id, state, bytes, payload) {
      if (cancelled.delete(id)) return cancelJobState(state, '已取消');
      const exceedsBudget = heldBytes + bytes > maxBytes;
      if (exceedsBudget) {
        return cancelJobState(state, `页面视频总量超过 ${formatBytes(maxBytes)}，未保存该视频`, 'over_budget');
      }
      const heldState: VideoJobState = {
        ...state,
        phase: 'held',
        received: bytes,
        total: bytes,
        message: `已下载（${formatBytes(bytes)}），等待文章保存…`,
        updatedAt: Date.now(),
      };
      const timer = setTimeout(() => {
        const expired = remove(id);
        if (expired) options.onExpire(cancelJobState(expired.state, '已取消：等待文章保存超时'));
      }, ttlMs);
      entries.set(id, { state: heldState, bytes, payload, timer });
      heldBytes += bytes;
      return heldState;
    },
    take: remove,
    discard(id) {
      const entry = remove(id);
      if (entry) return cancelJobState(entry.state, '已取消（文章未保存）');
      cancelled.add(id);
      return undefined;
    },
    takeCancellation: (id) => cancelled.delete(id),
  };
}

export interface PrefetchSummary {
  /** 已暂存、可提交的任务 */
  held: string[];
  /** 因体积超限放弃的个数（不算失败） */
  skipped: number;
  /** 还在排队或下载的个数 */
  pending: number;
  /** 第一个下载失败的原因；没有失败为 null */
  failure: string | null;
}

/** 根据任务状态汇总一批暂存任务的进展 */
export function summarizePrefetch(jobIds: string[], jobs: VideoJobState[]): PrefetchSummary {
  const summary: PrefetchSummary = { held: [], skipped: 0, pending: 0, failure: null };
  for (const id of jobIds) {
    const job = jobs.find((item) => item.id === id);
    if (!job) {
      summary.failure ??= '视频下载任务状态丢失，请重试。';
      continue;
    }
    if (job.phase === 'held') {
      summary.held.push(id);
      continue;
    }
    if (!isTerminalPhase(job.phase)) {
      summary.pending += 1;
      continue;
    }
    if (job.skipReason) {
      summary.skipped += 1;
      continue;
    }
    summary.failure ??= job.message || '视频下载失败';
  }
  return summary;
}

export interface AwaitPrefetchDeps {
  loadJobs(): Promise<VideoJobState[]>;
  /** 等到任务状态可能有变化时返回（实现应自带超时，避免漏通知后一直等） */
  waitForChange(): Promise<void>;
  discard(jobIds: string[]): Promise<void>;
  /** 每次读到任务状态时回调（只含这批任务），用于显示进度 */
  onProgress?(jobs: VideoJobState[]): void;
  /** 这么久没有任何任务有进展就判定卡死，默认 PREFETCH_STALL_MS */
  stallMs?: number;
  now?(): number;
}

function jobsOf(jobIds: string[], jobs: VideoJobState[]): VideoJobState[] {
  return jobs.filter((job) => jobIds.includes(job.id));
}

/** 「第几个 / 共几个」里的第几个：已有结果的个数 + 1，不超过总数 */
function currentIndex(finished: number, total: number): number {
  return Math.min(finished + 1, total);
}

/** 保存整页时下载阶段的进度文案，如「正在下载视频 1/2：45%（12 MB / 30 MB）」 */
export function prefetchProgressText(jobIds: string[], jobs: VideoJobState[]): string {
  const batch = jobsOf(jobIds, jobs);
  const finished = batch.filter((job) => job.phase === 'held' || isTerminalPhase(job.phase)).length;
  const prefix = `正在下载视频 ${currentIndex(finished, jobIds.length)}/${jobIds.length}`;
  const active = batch.find((job) => job.phase === 'downloading');
  if (!active) return `${prefix}…`;
  if (active.total > 0) {
    const percent = Math.min(100, Math.floor((active.received / active.total) * 100));
    return `${prefix}：${percent}%（${formatBytes(active.received)} / ${formatBytes(active.total)}）`;
  }
  return `${prefix}：${formatBytes(active.received)}`;
}

/** 文章已保存、视频上传阶段的进度文案（上传没有字节级进度，只显示第几个） */
export function commitProgressText(jobIds: string[], jobs: VideoJobState[]): string {
  const finished = jobsOf(jobIds, jobs).filter((job) => isTerminalPhase(job.phase)).length;
  return `文章已保存，正在写入视频 ${currentIndex(finished, jobIds.length)}/${jobIds.length}…`;
}

export interface CommittedVideosResult {
  /** 已写入文章 */
  written: number;
  /** 上传或写入失败 */
  failed: number;
  /** 等待超时时仍未结束（后台可能还在继续） */
  unfinished: number;
}

export type AwaitCommittedDeps = Omit<AwaitPrefetchDeps, 'discard'>;

/** 上传单个大视频期间没有进度上报，判定卡死的时限要比下载宽松 */
export const COMMIT_STALL_MS = 5 * 60 * 1000;

/** 等一批已提交的视频全部上传结束；不抛错、不取消任务，只汇总结果 */
export async function awaitCommittedVideos(
  jobIds: string[],
  deps: AwaitCommittedDeps,
): Promise<CommittedVideosResult> {
  const now = deps.now ?? Date.now;
  const stallMs = deps.stallMs ?? COMMIT_STALL_MS;
  let lastKey = '';
  let lastProgressAt = now();
  for (;;) {
    const changed = deps.waitForChange();
    const jobs = await deps.loadJobs();
    const batch = jobsOf(jobIds, jobs);
    deps.onProgress?.(batch);
    const written = batch.filter((job) => job.phase === 'done').length;
    const finished = batch.filter((job) => isTerminalPhase(job.phase)).length;
    const missing = jobIds.length - batch.length;
    const failed = finished - written + missing;
    const unfinished = jobIds.length - written - failed;
    if (unfinished === 0) return { written, failed, unfinished };

    const key = prefetchProgressKey(jobIds, jobs);
    if (key !== lastKey) {
      lastKey = key;
      lastProgressAt = now();
    }
    const stalled = now() - lastProgressAt >= stallMs;
    if (stalled) return { written, failed, unfinished };
    await changed;
  }
}

/** 下载期间进度会持续上报；这么久毫无动静说明后台下载已经中断 */
export const PREFETCH_STALL_MS = 90 * 1000;

/** 一批任务的进展指纹：任何一个任务有更新都会变 */
function prefetchProgressKey(jobIds: string[], jobs: VideoJobState[]): string {
  return jobIds
    .map((id) => {
      const job = jobs.find((item) => item.id === id);
      return job ? `${job.phase}:${job.received}:${job.updatedAt}` : '-';
    })
    .join('|');
}

/**
 * 等一批暂存任务全部有结果。
 * 任何一个下载失败（或长时间没有进展）就丢弃其余的并返回失败；体积超限的只计入 skipped。
 */
export async function awaitPrefetchedVideos(jobIds: string[], deps: AwaitPrefetchDeps): Promise<VideoPrefetchResponse> {
  const now = deps.now ?? Date.now;
  const stallMs = deps.stallMs ?? PREFETCH_STALL_MS;
  let lastKey = '';
  let lastProgressAt = now();
  for (;;) {
    // 先开始等变化再读状态，避免读完到开始等之间的更新被漏掉
    const changed = deps.waitForChange();
    const jobs = await deps.loadJobs();
    deps.onProgress?.(jobsOf(jobIds, jobs));
    const summary = summarizePrefetch(jobIds, jobs);
    if (summary.failure !== null) {
      await deps.discard(jobIds);
      return { ok: false, message: summary.failure, downloadFailed: true };
    }
    if (summary.pending === 0) return { ok: true, jobIds: summary.held, skipped: summary.skipped };

    const key = prefetchProgressKey(jobIds, jobs);
    if (key !== lastKey) {
      lastKey = key;
      lastProgressAt = now();
    }
    const stalled = now() - lastProgressAt >= stallMs;
    if (stalled) {
      await deps.discard(jobIds);
      return { ok: false, message: '视频下载长时间没有进展，已取消。', downloadFailed: true };
    }
    await changed;
  }
}

/** 附加进文章的视频：meta 带上 attach_to / slot / name；普通视频不带 */
function attachMetaOf(job: VideoSaveRequest): Pick<VideoMeta, 'attach_to' | 'slot' | 'name'> {
  if (!job.attachTo) return {};
  const slot = typeof job.slot === 'number' ? { slot: job.slot } : {};
  const name = job.name ? { name: job.name } : {};
  return { attach_to: job.attachTo, ...slot, ...name };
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
