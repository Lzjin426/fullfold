import { tf } from './i18n';
/**
 * 后台保存（右键菜单 / 快捷键 / 收藏）的投递流程。
 *
 * 抽成独立模块是为了让「保存成功时提示必须发回原标签页」这类行为可被单测覆盖：
 * 每条通知都显式带上 tabId，成功提示才会覆盖掉同页的「正在保存」轻提示。
 */

import type { CapturePayload, CaptureReport } from './types';
import { captureReportCounts, captureReportMessage } from './report';
import { describeFailure } from './errors';
import {
  captureFailureNotice,
  captureSuccessNotice,
  offlineQueuedNotice,
  unpairedNotice,
} from './notify';
import type { Notice } from './notify';
import { editionOf } from './edition';
import type { BridgeEdition } from './edition';

export type DeliverOutcome = 'saved' | 'queued' | 'failed';

export interface DeliverDeps {
  loadToken: (edition?: BridgeEdition) => Promise<string | null>;
  probeBridge: () => Promise<
    { ok: true; port: number; health?: { edition?: string } } | { ok: false }
  >;
  sendCapture: (
    port: number,
    token: string,
    payload: CapturePayload,
  ) => Promise<{ ok: true; report: CaptureReport } | { ok: false; code: string; message: string }>;
  enqueueOffline: (payload: CapturePayload, label: string) => Promise<number>;
  /** 入队后安排自动重试（后台注册 alarm） */
  afterQueue: () => Promise<void>;
  clearToken: (edition?: BridgeEdition) => Promise<void>;
  checkLimits: (payload: CapturePayload) => string | null;
  announce: (notice: Notice, message: string, ok: boolean, tabId: number | null) => Promise<void>;
}

export interface DeliverOptions {
  /** 送达后先不发成功提示，由调用方补上后续步骤的结果再发 */
  deferSuccess?: boolean;
  /** 需要并入「离线队列」提示的补充说明（如图片超出单篇上限）。 */
  note?: string;
}

export interface DeliverResult {
  outcome: DeliverOutcome;
  /** 仅 `saved` 时存在：桌面端返回的入库报告 */
  report?: CaptureReport;
}

export async function deliverCapture(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  deps: DeliverDeps,
): Promise<DeliverOutcome> {
  const delivered = await deliverCaptureWithReport(payload, label, tabId, deps);
  return delivered.outcome;
}

/** 与 `deliverCapture` 相同，但带回桌面端报告，并可推迟成功提示。 */
export async function deliverCaptureWithReport(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  deps: DeliverDeps,
  options: DeliverOptions = {},
): Promise<DeliverResult> {
  const limitIssue = deps.checkLimits(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    await deps.announce(captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed' };
  }

  const probe = await deps.probeBridge();
  if (!probe.ok) {
    // 桌面端未运行：只要存过任意版本的 token 就进离线队列，从未配对则提示去配对。
    const token = await deps.loadToken();
    if (!token) {
      const notice = unpairedNotice();
      await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return { outcome: 'failed' };
    }
    const count = await deps.enqueueOffline(payload, label);
    await deps.afterQueue();
    const notice = offlineQueuedNotice(count);
    if (options.note) notice.sub = `${notice.sub} ${options.note}`;
    await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return { outcome: 'queued' };
  }

  const edition = editionOf(probe.health);
  const token = await deps.loadToken(edition);
  if (!token) {
    const notice = unpairedNotice();
    await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return { outcome: 'failed' };
  }

  const result = await deps.sendCapture(probe.port, token, payload);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      const count = await deps.enqueueOffline(payload, label);
      await deps.afterQueue();
      const notice = offlineQueuedNotice(count);
      if (options.note) notice.sub = `${notice.sub} ${options.note}`;
      await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return { outcome: 'queued' };
    }
    if (result.code === 'unauthorized') {
      await deps.clearToken(edition);
      const notice = unpairedNotice();
      await deps.announce(notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return { outcome: 'failed' };
    }
    const reason = describeFailure(result.message).message;
    await deps.announce(captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed' };
  }

  const report = result.report;
  if (options.deferSuccess) return { outcome: 'saved', report };
  const detail = `${captureReportMessage(label, report)}。`;
  // tabId 必须透传：否则原网页上 sticky 的「正在保存」提示不会被结果覆盖。
  await deps.announce(
    captureSuccessNotice(label, tf('{0}，可在桌面端收件箱查看。', captureReportCounts(report, ' · '))),
    detail,
    true,
    tabId,
  );
  return { outcome: 'saved', report };
}
