/**
 * offscreen 文档：串行执行视频保存任务（下载 → 上传），进度回报给 background。
 * offscreen 文档只能使用 chrome.runtime，日志也经消息交给 background 写入。
 */
import { createDiagLogger, relaySink } from '../lib/diagLog';
import { isTerminalPhase, runVideoJob, VIDEO_MSG, type VideoJob, type VideoJobState } from '../lib/videoJob';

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

function isRunMessage(msg: unknown): msg is { target: 'offscreen'; type: string; job: VideoJob } {
  if (typeof msg !== 'object' || msg === null) return false;
  const v = msg as Record<string, unknown>;
  return v.target === 'offscreen' && v.type === VIDEO_MSG.run && typeof v.job === 'object' && v.job !== null;
}

chrome.runtime.onMessage.addListener((msg: unknown, _sender, sendResponse) => {
  if (!isRunMessage(msg)) return false;
  const job = msg.job;
  queue = queue.then(() => runVideoJob(job, { logger, onUpdate: (state) => void report(state) })).catch(() => {});
  sendResponse({ accepted: true });
  return false;
});
