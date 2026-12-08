/**
 * background 侧的视频功能：被动嗅探、任务派发到 offscreen 文档、DNR Referer 规则、右键菜单。
 */
import { probeBridge } from './lib/bridge';
import {
  chromeLocalDiagStore,
  createDiagLogger,
  DIAG_EVENTS,
  DIAG_MESSAGE_TYPE,
  isDiagEntry,
  storeSink,
  type DiagLogger,
} from './lib/diagLog';
import { refererForImage } from './lib/imageFetch';
import { loadToken } from './lib/session';
import {
  classifyVideoUrl,
  errorText,
  isSniffCandidate,
  PROTOCOL_TOO_LOW_MESSAGE,
  protocolSupportsVideo,
  VIDEO_EXTENSIONS,
} from './lib/video';
import {
  awaitPrefetchedVideos,
  initialJobState,
  isTerminalPhase,
  parseJobStates,
  upsertJobState,
  VIDEO_JOBS_KEY,
  VIDEO_MSG,
  type VideoJob,
  type VideoJobState,
  type VideoPrefetchResponse,
  type VideoSaveRequest,
  type VideoSaveResponse,
} from './lib/videoJob';
import { chromeScanFrames } from './lib/videoDiscover';
import { createSerialQueue, createSniffWriter, loadSniffedVideos } from './lib/videoSniff';
import { fetchTweetVideosCached, isXPage, resolveXSpots, X_UNAVAILABLE_REASON, xSpotsOf } from './lib/xVideo';

const OFFSCREEN_PATH = 'offscreen.html';
const VIDEO_RULE_MIN_ID = 47900;
const VIDEO_RULE_MAX_ID = 47999;
/** xhr 嗅探只订阅路径含视频后缀的请求，避免每个 XHR 都唤醒 Service Worker */
const XHR_VIDEO_PATTERNS = VIDEO_EXTENSIONS.map((ext) => `*://*/*.${ext}*`);

const diagSink = storeSink(chromeLocalDiagStore());
const diag = createDiagLogger(diagSink);
/** background 内其他模块共用的诊断日志（直接写 storage） */
export const backgroundDiag: DiagLogger = diag;
const sniffWriter = createSniffWriter();

export interface VideoStatusHooks {
  busy(): void;
  succeed(message: string): Promise<void>;
  fail(message: string): Promise<void>;
}

// ───────────────────────── 被动嗅探 ─────────────────────────

function onSniffRequest(details: chrome.webRequest.OnBeforeRequestDetails): undefined {
  const info = { type: details.type, url: details.url, tabId: details.tabId };
  if (!isSniffCandidate(info)) return undefined;
  void sniffWriter.record(details.tabId, { url: details.url, type: details.type, at: Date.now() }).then((added) => {
    if (added) diag.info(DIAG_EVENTS.sniffHit, { tabId: details.tabId, type: details.type, url: details.url });
  });
  return undefined;
}

/** 必须在 Service Worker 顶层同步调用，保证被回收唤醒后仍能收到事件 */
export function registerVideoSniffing(): void {
  chrome.webRequest.onBeforeRequest.addListener(onSniffRequest, { urls: ['<all_urls>'], types: ['media'] });
  chrome.webRequest.onBeforeRequest.addListener(onSniffRequest, {
    urls: XHR_VIDEO_PATTERNS,
    types: ['xmlhttprequest'],
  });
  chrome.tabs.onRemoved.addListener((tabId) => {
    void sniffWriter.clear(tabId);
  });
  // 顶层 URL 变化（含 SPA pushState，不含仅 hash 变化）视为换页，清空该标签页的嗅探记录
  chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
    if (!changeInfo.url) return;
    void sniffWriter.navigate(tabId, changeInfo.url);
  });
}

// ───────────────────────── 任务状态 ─────────────────────────

const serialize = createSerialQueue();

async function loadJobs(): Promise<VideoJobState[]> {
  const data = await chrome.storage.session.get(VIDEO_JOBS_KEY);
  return parseJobStates(data[VIDEO_JOBS_KEY]);
}

async function saveJobs(jobs: VideoJobState[]): Promise<void> {
  await chrome.storage.session.set({ [VIDEO_JOBS_KEY]: jobs });
}

// ───────────────────────── offscreen 文档 ─────────────────────────

async function hasOffscreenDocument(): Promise<boolean> {
  const contexts = await chrome.runtime.getContexts({
    contextTypes: ['OFFSCREEN_DOCUMENT'],
    documentUrls: [chrome.runtime.getURL(OFFSCREEN_PATH)],
  });
  return contexts.length > 0;
}

/** 返回 true 表示本次新建（之前的未完成任务已随旧文档丢失） */
async function ensureOffscreenDocument(): Promise<boolean> {
  if (await hasOffscreenDocument()) return false;
  await chrome.offscreen.createDocument({
    url: OFFSCREEN_PATH,
    reasons: [chrome.offscreen.Reason.BLOBS],
    justification: '在后台下载网页视频并上传到本地 Fullfold，弹窗关闭也不中断',
  });
  return true;
}

async function closeOffscreenDocument(): Promise<void> {
  if (!(await hasOffscreenDocument())) return;
  await chrome.offscreen.closeDocument().catch(() => {});
}

interface OffscreenReply {
  accepted?: boolean;
  jobIds?: string[];
}

async function sendToOffscreen(message: Record<string, unknown>): Promise<OffscreenReply> {
  // 新建的文档可能还没注册监听，短暂重试
  let lastError: unknown;
  for (let attempt = 0; attempt < 10; attempt += 1) {
    try {
      const reply = (await chrome.runtime.sendMessage({ ...message, target: 'offscreen' })) as OffscreenReply | undefined;
      if (reply?.accepted) return reply;
      lastError = new Error('offscreen 未确认接收任务');
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}

// ───────────────────────── DNR Referer ─────────────────────────

/** 为视频所在 host 安装 Referer 会话规则，只作用于扩展自身发起的请求（tabIds = TAB_ID_NONE） */
async function installVideoRefererRule(videoUrl: string, pageUrl: string): Promise<number | undefined> {
  let host = '';
  try {
    host = new URL(videoUrl).hostname.toLowerCase();
  } catch {
    return undefined;
  }
  if (!host) return undefined;
  const used = new Set((await chrome.declarativeNetRequest.getSessionRules()).map((rule) => rule.id));
  let id = VIDEO_RULE_MIN_ID;
  while (used.has(id) && id <= VIDEO_RULE_MAX_ID) id += 1;
  if (id > VIDEO_RULE_MAX_ID) return undefined;
  const { RuleActionType, HeaderOperation, ResourceType } = chrome.declarativeNetRequest;
  await chrome.declarativeNetRequest.updateSessionRules({
    addRules: [
      {
        id,
        priority: 2,
        action: {
          type: RuleActionType.MODIFY_HEADERS,
          requestHeaders: [{ header: 'Referer', operation: HeaderOperation.SET, value: refererForImage(videoUrl, pageUrl) }],
        },
        condition: {
          requestDomains: [host],
          resourceTypes: [ResourceType.XMLHTTPREQUEST, ResourceType.MEDIA, ResourceType.OTHER],
          tabIds: [chrome.tabs.TAB_ID_NONE],
        },
      },
    ],
  });
  return id;
}

async function removeRule(ruleId: number | undefined): Promise<void> {
  if (ruleId === undefined) return;
  await chrome.declarativeNetRequest.updateSessionRules({ removeRuleIds: [ruleId] }).catch(() => {});
}

// ───────────────────────── 发起保存 ─────────────────────────

function newJobId(): string {
  return `v_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
}

function reject(message: string, details: Record<string, unknown> = {}): VideoSaveResponse {
  diag.warn(DIAG_EVENTS.jobRejected, { message, ...details });
  return { ok: false, message };
}

/** 校验配对与桥状态后把任务逐个交给 offscreen；hold = true 时只下载并暂存 */
function dispatchVideoJobs(requests: VideoSaveRequest[], hold: boolean): Promise<VideoSaveResponse> {
  return serialize(async () => {
    const saveable = requests.filter((req) => classifyVideoUrl(req.videoUrl) === 'ok');
    if (saveable.length === 0) return reject('没有可保存的视频地址（blob:/HLS 流暂不支持）。', { count: requests.length });

    const token = await loadToken();
    if (!token) return reject('尚未配对：点击工具栏的 Fullfold 图标，输入 6 位配对码后再保存。');
    const probe = await probeBridge();
    // 视频体积大，不进离线队列
    if (!probe.ok) return reject(probe.message, { code: probe.code });
    if (!protocolSupportsVideo(probe.health.protocol)) {
      diag.warn(DIAG_EVENTS.protocolTooLow, { protocol: probe.health.protocol, port: probe.port });
      return { ok: false, message: PROTOCOL_TOO_LOW_MESSAGE };
    }

    let createdNew = false;
    try {
      createdNew = await ensureOffscreenDocument();
    } catch (error) {
      return reject(`无法启动后台下载：${errorText(error)}`);
    }
    let jobs = await loadJobs();
    if (createdNew) jobs = await abandonStaleJobs(jobs);

    const jobIds: string[] = [];
    for (const req of saveable) {
      const job: VideoJob = { ...req, id: newJobId(), port: probe.port, token, ...(hold ? { hold: true } : {}) };
      const ruleId = await installVideoRefererRule(job.videoUrl, job.pageUrl).catch(() => undefined);
      jobs = upsertJobState(jobs, initialJobState(job, ruleId));
      await saveJobs(jobs);
      try {
        await sendToOffscreen({ type: VIDEO_MSG.run, job });
      } catch (error) {
        const message = `无法启动后台下载：${errorText(error)}`;
        await removeRule(ruleId);
        jobs = upsertJobState(jobs, { ...initialJobState(job), phase: 'error', message });
        await saveJobs(jobs);
        return reject(message, { url: job.videoUrl });
      }
      diag.info(DIAG_EVENTS.jobDispatched, { jobId: job.id, url: job.videoUrl, ruleId: ruleId ?? null, hold });
      jobIds.push(job.id);
    }
    return { ok: true, jobIds };
  });
}

export async function startVideoSave(requests: VideoSaveRequest[], hooks: VideoStatusHooks): Promise<VideoSaveResponse> {
  const response = await dispatchVideoJobs(requests, false);
  if (response.ok) hooks.busy();
  return response;
}

// ───────────────────────── 先下载、后提交（保存整页） ─────────────────────────

const jobUpdateListeners = new Set<() => void>();
/** 没收到更新通知时也定期重查一次，防止漏掉通知后一直等 */
const JOB_RECHECK_MS = 2000;

function nextJobUpdate(): Promise<void> {
  return new Promise((resolve) => {
    const done = (): void => {
      clearTimeout(timer);
      jobUpdateListeners.delete(done);
      resolve();
    };
    const timer = setTimeout(done, JOB_RECHECK_MS);
    jobUpdateListeners.add(done);
  });
}

/** 只派发「下载并暂存」任务，立即返回任务 ID（弹窗自己盯任务状态，不占着消息通道等） */
export function startVideoPrefetch(requests: VideoSaveRequest[]): Promise<VideoSaveResponse> {
  return dispatchVideoJobs(requests, true);
}

/** 下载并暂存一批视频，全部有结果后返回（background 自己发起的保存整页用） */
export async function prefetchVideos(requests: VideoSaveRequest[]): Promise<VideoPrefetchResponse> {
  const dispatched = await startVideoPrefetch(requests);
  if (!dispatched.ok) return dispatched;
  return awaitPrefetchedVideos(dispatched.jobIds, {
    loadJobs,
    waitForChange: nextJobUpdate,
    discard: discardVideos,
  });
}

/** 文章已保存：把暂存的视频上传并附加进文章 */
export async function commitVideos(
  jobIds: string[],
  attachTo: string,
  hooks: VideoStatusHooks,
): Promise<VideoSaveResponse> {
  if (jobIds.length === 0) return { ok: true, jobIds: [] };
  try {
    const reply = await sendToOffscreen({ type: VIDEO_MSG.commit, jobIds, attachTo });
    const accepted = reply.jobIds ?? [];
    if (accepted.length > 0) hooks.busy();
    return { ok: true, jobIds: accepted };
  } catch (error) {
    return reject(`无法提交已下载的视频：${errorText(error)}`, { count: jobIds.length });
  }
}

/** 文章没存成：丢弃暂存的视频（还在排队或下载中的也一并取消） */
export async function discardVideos(jobIds: string[]): Promise<void> {
  if (jobIds.length === 0) return;
  await sendToOffscreen({ type: VIDEO_MSG.discard, jobIds }).catch(() => {});
}

/** 旧 offscreen 文档已不存在时，残留的进行中任务不会再有进展，标记为中断 */
async function abandonStaleJobs(jobs: VideoJobState[]): Promise<VideoJobState[]> {
  const next: VideoJobState[] = [];
  for (const job of jobs) {
    if (isTerminalPhase(job.phase)) {
      next.push(job);
      continue;
    }
    await removeRule(job.ruleId);
    next.push({ ...job, phase: 'error', message: '任务已中断（后台下载进程被关闭），请重试。', updatedAt: Date.now() });
  }
  return next;
}

function notifyJobUpdate(): void {
  for (const listener of Array.from(jobUpdateListeners)) listener();
}

async function announceFinishedJob(state: VideoJobState, hooks: VideoStatusHooks): Promise<void> {
  // 暂存阶段的结果、以及被取消的任务，由发起保存的流程统一提示
  const isSilent = state.hold === true || state.phase === 'cancelled';
  if (isSilent) return;
  if (state.phase === 'done') {
    const label = state.pageTitle ? `「${state.pageTitle.slice(0, 40)}」` : '';
    // done 状态的 message 就是 describeReport 的文案（见 runVideoJob）
    await hooks.succeed(`${state.message}${label}`);
    return;
  }
  // 文章已保存后才上传：这一步失败不影响文章本身，只提示这一个视频没保存
  const message = state.attachTo ? `1 个视频未保存：${state.message}` : state.message;
  await hooks.fail(message);
}

function handleJobUpdate(state: VideoJobState, hooks: VideoStatusHooks): Promise<void> {
  return serialize(async () => {
    const jobs = upsertJobState(await loadJobs(), state);
    await saveJobs(jobs);
    notifyJobUpdate();
    // 暂存完成：下载用的 Referer 规则已不需要
    if (state.phase === 'held') await removeRule(jobs.find((job) => job.id === state.id)?.ruleId);
    if (!isTerminalPhase(state.phase)) return;

    const stored = jobs.find((job) => job.id === state.id);
    await removeRule(stored?.ruleId);
    await announceFinishedJob(state, hooks);
    const stillRunning = jobs.some((job) => !isTerminalPhase(job.phase));
    if (!stillRunning) await closeOffscreenDocument();
  });
}

// ───────────────────────── 右键菜单 ─────────────────────────

/**
 * 右键视频：srcUrl 是普通 http(s) 地址时直接用；是 blob:（MSE 流）或缺失时，
 * 退回该标签页最近一次嗅探到的可下载地址；都没有则报不支持。
 * X / Twitter 的视频都是 blob:，按所在推文取最高清晰度的直链。
 */
export async function handleSaveVideoMenu(
  info: chrome.contextMenus.OnClickData,
  tab: chrome.tabs.Tab,
  hooks: VideoStatusHooks,
): Promise<void> {
  const tabId = tab.id as number;
  const pageUrl = tab.url || info.pageUrl || '';
  const pageTitle = tab.title || '';
  const srcUrl = info.srcUrl || '';
  const srcKind = classifyVideoUrl(srcUrl);

  if (srcKind === 'hls') {
    diag.warn(DIAG_EVENTS.filtered, { tabId, hls: [srcUrl], via: 'context-menu' });
    await hooks.fail('HLS（.m3u8）流媒体暂不支持保存。');
    return;
  }

  const isXStream = srcKind !== 'ok' && isXPage(pageUrl);
  if (isXStream) {
    const request = await xVideoRequest(tabId, srcUrl);
    if (!request) {
      diag.warn(DIAG_EVENTS.noVideo, { tabId, pageUrl, srcUrl, via: 'context-menu', site: 'x' });
      await hooks.fail(`无法获取这个 X 视频的下载地址（${X_UNAVAILABLE_REASON}）。`);
      return;
    }
    const result = await startVideoSave([request], hooks);
    if (!result.ok) await hooks.fail(result.message);
    return;
  }

  let videoUrl = srcKind === 'ok' ? srcUrl : '';
  if (!videoUrl) {
    if (srcKind === 'blob') diag.warn(DIAG_EVENTS.filtered, { tabId, blob: [srcUrl], via: 'context-menu' });
    const sniffed = await loadSniffedVideos(tabId).catch(() => []);
    const fallback = sniffed.filter((item) => classifyVideoUrl(item.url) === 'ok').at(-1);
    if (!fallback) {
      diag.warn(DIAG_EVENTS.noVideo, { tabId, pageUrl, srcUrl, sniffed: sniffed.length, via: 'context-menu' });
      await hooks.fail('该视频为 blob: 流（MSE），且未嗅探到可直接下载的地址，暂不支持保存。可先播放视频再重试。');
      return;
    }
    videoUrl = fallback.url;
  }

  const result = await startVideoSave([{ videoUrl, pageUrl, pageTitle }], hooks);
  if (!result.ok) await hooks.fail(result.message);
}

/** 右键的 X 视频：按 blob: 地址在页面上找到它所在的推文，取最高清晰度 */
async function xVideoRequest(tabId: number, srcUrl: string): Promise<VideoSaveRequest | null> {
  const frames = await chromeScanFrames(tabId).catch(() => []);
  const spot = xSpotsOf(frames).find((candidate) => srcUrl !== '' && candidate.src === srcUrl);
  if (!spot) return null;
  const resolved = await resolveXSpots([spot], fetchTweetVideosCached);
  for (const failure of resolved.failures) diag.warn(DIAG_EVENTS.xVideoUnavailable, { ...failure });
  const video = resolved.candidates[0];
  if (!video) return null;
  return { videoUrl: video.url, pageUrl: video.sourceUrl || '', pageTitle: video.title || '' };
}

// ───────────────────────── 消息 ─────────────────────────

function messageType(msg: unknown): string {
  if (typeof msg !== 'object' || msg === null) return '';
  const type = (msg as { type?: unknown }).type;
  return typeof type === 'string' ? type : '';
}

function requestList(msg: unknown): VideoSaveRequest[] {
  const requests = (msg as { requests?: unknown }).requests;
  return Array.isArray(requests) ? (requests as VideoSaveRequest[]) : [];
}

function jobIdList(msg: unknown): string[] {
  const jobIds = (msg as { jobIds?: unknown }).jobIds;
  return Array.isArray(jobIds) ? jobIds.filter((id): id is string => typeof id === 'string') : [];
}

/**
 * 处理视频相关的 runtime 消息；返回 true 表示已接管（会异步 sendResponse）。
 */
export function handleVideoMessage(
  msg: unknown,
  sendResponse: (response: unknown) => void,
  hooks: VideoStatusHooks,
): boolean {
  const type = messageType(msg);
  const isForOffscreen = (msg as { target?: unknown } | null)?.target === 'offscreen';
  if (!type || isForOffscreen) return false;

  if (type === DIAG_MESSAGE_TYPE) {
    const entry = (msg as { entry?: unknown }).entry;
    if (!isDiagEntry(entry)) return false;
    void diagSink.write(entry).then(() => sendResponse({ ok: true }));
    return true;
  }
  if (type === VIDEO_MSG.save) {
    void startVideoSave(requestList(msg), hooks).then(sendResponse);
    return true;
  }
  if (type === VIDEO_MSG.prefetch) {
    void startVideoPrefetch(requestList(msg)).then(sendResponse);
    return true;
  }
  if (type === VIDEO_MSG.commit) {
    const attachTo = (msg as { attachTo?: unknown }).attachTo;
    if (typeof attachTo !== 'string') return false;
    void commitVideos(jobIdList(msg), attachTo, hooks).then(sendResponse);
    return true;
  }
  if (type === VIDEO_MSG.discard) {
    void discardVideos(jobIdList(msg)).then(() => sendResponse({ ok: true }));
    return true;
  }
  if (type === VIDEO_MSG.update) {
    const state = (msg as { state?: unknown }).state as VideoJobState | undefined;
    if (!state?.id) return false;
    void handleJobUpdate(state, hooks).then(() => sendResponse({ ok: true }));
    return true;
  }
  return false;
}
