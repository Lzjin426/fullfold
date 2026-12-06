/**
 * offscreen 文档：串行执行视频保存任务（下载 → 上传），进度回报给 background。
 * offscreen 文档只能使用 chrome.runtime，日志也经消息交给 background 写入。
 *
 * 「保存整页」附带的视频先下载并暂存在这里（Blob 留在内存），
 * 等 background 发来 commit（文章已保存）再上传，或 discard（文章没存成）后丢弃。
 */
import { createDiagLogger, relaySink } from '../lib/diagLog';
import type { DownloadedVideo } from '../lib/videoDownload';
import {
  cancelJobState,
  createHeldVideoStore,
  downloadVideoJob,
  initialJobState,
  isTerminalPhase,
  runVideoJob,
  uploadHeldVideoJob,
  VIDEO_MSG,
  type VideoJob,
  type VideoJobState,
} from '../lib/videoJob';

const logger = createDiagLogger(relaySink(null));
let queue: Promise<unknown> = Promise.resolve();

const TERMINAL_REPORT_ATTEMPTS = 5;

/** 中间进度丢了无妨；终态（完成/失败）必须送达，失败时重试几次 */
async function report(state: VideoJobState): Promise<void> {
  const attempts = isTerminalPhase(state.phase) ? TERMINAL_REPORT_ATTEMPTS : 1;
  for (let i = 0; i < attempts; i += 1) {
    try {
      await chrome.runtime.sendMessage({ target: 'background', type: VIDEO_MSG.update, state });
      return;
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
  }
}

const jobDeps = { logger, onUpdate: (state: VideoJobState) => void report(state) };

const held = createHeldVideoStore<{ job: VideoJob; downloaded: DownloadedVideo }>({
  onExpire: (state) => void report(state),
});

function enqueue(task: () => Promise<unknown>): void {
  queue = queue.then(task).catch(() => {});
}

async function prefetch(job: VideoJob): Promise<void> {
  if (held.takeCancellation(job.id)) {
    await report(cancelJobState(initialJobState(job), '已取消'));
    return;
  }
  const { state, downloaded } = await downloadVideoJob(job, jobDeps);
  if (!downloaded) return;
  await report(held.hold(job.id, state, downloaded.bytes, { job, downloaded }));
}

function commit(jobIds: string[], attachTo: string): string[] {
  const accepted: string[] = [];
  for (const id of jobIds) {
    const entry = held.take(id);
    if (!entry) continue;
    accepted.push(id);
    const job: VideoJob = { ...entry.payload.job, attachTo, hold: false };
    enqueue(() => uploadHeldVideoJob(job, entry.payload.downloaded, entry.state, jobDeps));
  }
  return accepted;
}

function discard(jobIds: string[]): void {
  for (const id of jobIds) {
    const state = held.discard(id);
    if (state) void report(state);
  }
}

interface OffscreenMessage {
  target: 'offscreen';
  type: string;
  job?: VideoJob;
  jobIds?: string[];
  attachTo?: string;
}

function isOffscreenMessage(msg: unknown): msg is OffscreenMessage {
  if (typeof msg !== 'object' || msg === null) return false;
  const v = msg as Record<string, unknown>;
  return v.target === 'offscreen' && typeof v.type === 'string';
}

chrome.runtime.onMessage.addListener((msg: unknown, _sender, sendResponse) => {
  if (!isOffscreenMessage(msg)) return false;
  const jobIds = Array.isArray(msg.jobIds) ? msg.jobIds : [];

  if (msg.type === VIDEO_MSG.run && msg.job) {
    const job = msg.job;
    enqueue(() => (job.hold ? prefetch(job) : runVideoJob(job, jobDeps)));
    sendResponse({ accepted: true });
    return false;
  }
  if (msg.type === VIDEO_MSG.commit && typeof msg.attachTo === 'string') {
    sendResponse({ accepted: true, jobIds: commit(jobIds, msg.attachTo) });
    return false;
  }
  if (msg.type === VIDEO_MSG.discard) {
    discard(jobIds);
    sendResponse({ accepted: true });
    return false;
  }
  return false;
});
