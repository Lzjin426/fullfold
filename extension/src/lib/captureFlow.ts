/**
 * 后台保存（右键菜单 / 快捷键 / 收藏）的投递流程。
 *
 * 抽成独立模块是为了让「保存成功时提示必须发回原标签页」这类行为可被单测覆盖：
 * 每条通知都显式带上 tabId，成功提示才会覆盖掉同页的「正在保存」轻提示。
 */

import type { CapturePayload, CaptureReport } from './types';
import { describeFailure } from './errors';
import {
  captureFailureNotice,
  captureSuccessNotice,
  offlineQueuedNotice,
  unpairedNotice,
} from './notify';
import type { Notice } from './notify';

export type DeliverOutcome = 'saved' | 'queued' | 'failed';

export interface DeliverDeps {
  loadToken: () => Promise<string | null>;
  probeBridge: () => Promise<{ ok: true; port: number } | { ok: false }>;
  sendCapture: (
    port: number,
    token: string,
    payload: CapturePayload,
  ) => Promise<{ ok: true; report: CaptureReport } | { ok: false; code: string; message: string }>;
  enqueueOffline: (payload: CapturePayload, label: string) => Promise<number>;
  /** 入队后安排自动重试（后台注册 alarm） */
  afterQueue: () => Promise<void>;
  clearToken: () => Promise<void>;
  checkLimits: (payload: CapturePayload) => string | null;
  announce: (notice: Notice, message: string, ok: boolean, tabId: number | null) => Promise<void>;
}

export async function deliverCapture(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  deps: DeliverDeps,
): Promise<DeliverOutcome> {
  const limitIssue = deps.checkLimits(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    await deps.announce(captureFailureNotice(reason), reason, false, tabId);
    return 'failed';
  }

  const token = await deps.loadToken();
  if (!token) {
    const notice = unpairedNotice();
    await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return 'failed';
  }

  const probe = await deps.probeBridge();
  if (!probe.ok) {
    const count = await deps.enqueueOffline(payload, label);
    await deps.afterQueue();
    const notice = offlineQueuedNotice(count);
    await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return 'queued';
  }

  const result = await deps.sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await deps.enqueueOffline(payload, label);
      await deps.afterQueue();
      const notice = offlineQueuedNotice(count);
      await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return 'queued';
    }
    if (result.code === 'unauthorized') {
      await deps.clearToken();
      const notice = unpairedNotice();
      await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return 'failed';
    }
    const reason = describeFailure(result.message).message;
    await deps.announce(captureFailureNotice(reason), reason, false, tabId);
    return 'failed';
  }

  const report = result.report;
  const parts = [`新增 ${report.accepted}`];
  if (report.duplicates > 0) parts.push(`重复 ${report.duplicates}`);
  if (report.failed.length > 0) parts.push(`失败 ${report.failed.length}`);
  const detail = `${label}：${parts.join('，')}。`;
  // tabId 必须透传：否则原网页上 sticky 的「正在保存」提示不会被结果覆盖。
  await deps.announce(
    captureSuccessNotice(label, `${parts.join(' · ')}，可在桌面端收件箱查看。`),
    detail,
    true,
    tabId,
  );
  return 'saved';
}
