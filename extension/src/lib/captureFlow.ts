import { t, tf } from './i18n';
/**
 * 后台保存（右键菜单 / 快捷键 / 收藏）的投递流程。
 *
 * 抽成独立模块是为了让「保存成功时提示必须发回原标签页」这类行为可被单测覆盖：
 * 每条通知都显式带上 tabId，成功提示才会覆盖掉同页的「正在保存」轻提示。
 */

import type { BridgeHealth, CapturePayload, CaptureReport } from './types';
import { adaptPayloadForReceiver } from './imageFeedback';
import { captureReportCounts, captureReportMessage, classifyCaptureReport } from './report';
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
import { createCaptureRequestId } from './session';

export type DeliverOutcome = 'saved' | 'exists' | 'queued' | 'failed' | 'unknown';

export interface DeliverDeps {
  loadToken: (edition?: BridgeEdition) => Promise<string | null>;
  probeBridge: () => Promise<
    { ok: true; port: number; health?: BridgeHealth } | { ok: false }
  >;
  sendCapture: (
    port: number,
    token: string,
    payload: CapturePayload,
    requestId?: string,
  ) => Promise<{ ok: true; report: CaptureReport } | { ok: false; code: string; message: string }>;
  enqueueOffline: (payload: CapturePayload, label: string, requestId?: string) => Promise<number>;
  /** 入队后安排自动重试（后台注册 alarm） */
  afterQueue: () => Promise<void>;
  clearToken: (edition?: BridgeEdition, expectedToken?: string) => Promise<void>;
  checkLimits: (payload: CapturePayload) => string | null;
  announce: (notice: Notice, message: string, ok: boolean, tabId: number | null) => Promise<void>;
}

export interface DeliverOptions {
  /** 送达后先不发成功提示，由调用方补上后续步骤的结果再发 */
  deferSuccess?: boolean;
  /** 需要并入「离线队列」提示的补充说明（如图片超出单篇上限）。 */
  note?: string;
  /** 保存前已确定的降级说明（如原图不可用改用较小候选），成功与暂存提示都要如实带出。 */
  degradationNotes?: string[];
}

export interface DeliverResult {
  outcome: DeliverOutcome;
  /** 桌面端返回的入库报告（成功响应时存在，结果由 classifyCaptureReport 判定） */
  report?: CaptureReport;
  /** failed / unknown 时可直接展示的原因文案 */
  error?: string;
  /** 是否发生原图降级或旧桌面端格式转换。 */
  degraded?: boolean;
  /** 面向用户的降级/转换说明。 */
  note?: string;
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

/**
 * 提示层只是旁路通知：先保证保存结果稳定返回/回包，不被页面脚本阻塞、也不把提示异常
 * 变成未捕获拒绝。失败分支同样先回包，用户仍会在浮条/状态里看到真实结果。
 */
function announceNonBlocking(
  deps: DeliverDeps,
  notice: Notice,
  message: string,
  ok: boolean,
  tabId: number | null,
): void {
  try {
    void Promise.resolve(deps.announce(notice, message, ok, tabId)).catch(() => undefined);
  } catch {
    // announce 同步抛错也不能影响保存结果返回。
  }
}

async function queueOfflineOrFail(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  deps: DeliverDeps,
  queuedNote: string,
  requestId: string,
  initialNotes: string[],
): Promise<DeliverResult> {
  let count: number;
  try {
    count = await deps.enqueueOffline(payload, label, requestId);
    await deps.afterQueue();
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    const reason = detail || t('离线暂存失败：本地存储空间不足，请先打开桌面端或清理空间后重试。');
    announceNonBlocking(deps, captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed', error: reason };
  }
  const notice = offlineQueuedNotice(count);
  if (queuedNote) notice.sub = `${notice.sub} ${queuedNote}`;
  announceNonBlocking(deps, notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
  return {
    outcome: 'queued',
    ...(initialNotes.length > 0 ? { degraded: true, note: initialNotes.join(' ') } : {}),
  };
}

/** 与 `deliverCapture` 相同，但带回桌面端报告，并可推迟成功提示。 */
export async function deliverCaptureWithReport(
  payload: CapturePayload,
  label: string,
  tabId: number | null,
  deps: DeliverDeps,
  options: DeliverOptions = {},
): Promise<DeliverResult> {
  const initialNotes = (options.degradationNotes ?? [])
    .map((note) => note.trim())
    .filter(Boolean);
  const initialNote = initialNotes.join(' ');
  const queuedNote = [options.note, initialNote].filter(Boolean).join(' ');
  const requestId = createCaptureRequestId();
  const limitIssue = deps.checkLimits(payload);
  if (limitIssue) {
    const reason = describeFailure(limitIssue).message;
    announceNonBlocking(deps, captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed', error: reason };
  }

  const probe = await deps.probeBridge();
  if (!probe.ok) {
    // 桌面端未运行：只要存过任意版本的 token 就进离线队列，从未配对则提示去配对。
    const token = await deps.loadToken();
    if (!token) {
      const notice = unpairedNotice();
      announceNonBlocking(deps, notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return { outcome: 'failed', error: notice.sub || notice.title };
    }
    return queueOfflineOrFail(payload, label, tabId, deps, queuedNote, requestId, initialNotes);
  }

  const edition = editionOf(probe.health);
  const token = await deps.loadToken(edition);
  if (!token) {
    const notice = unpairedNotice();
    announceNonBlocking(deps, notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
    return { outcome: 'failed', error: notice.sub || notice.title };
  }

  const adapted = adaptPayloadForReceiver(payload, probe.health);
  // 原图候选降级在保存前已发生，暂存/重复也如实保留；格式转换只有真正新增入库才发生，
  // 旧桌面端遇到重复条目时不能声称已把原图转换成预览保存。
  const baseDegradationNote = initialNotes.join(' ');
  const baseDegradedFields = baseDegradationNote
    ? { degraded: true, note: baseDegradationNote }
    : {};
  const savedDegradationNote = [...initialNotes, ...adapted.notes.filter(Boolean)].join(' ');
  const savedDegradedFields = savedDegradationNote
    ? { degraded: true, note: savedDegradationNote }
    : {};
  const result = await deps.sendCapture(probe.port, token, adapted.payload, requestId);
  if (!result.ok) {
    if (result.code === 'network_error' || result.code === 'not_running') {
      return queueOfflineOrFail(payload, label, tabId, deps, queuedNote, requestId, initialNotes);
    }
    if (result.code === 'unauthorized') {
      await deps.clearToken(edition, token);
      const notice = unpairedNotice();
      announceNonBlocking(deps, notice, `${notice.title}：${notice.sub ?? ''}`, false, tabId);
      return { outcome: 'failed', error: notice.sub || notice.title };
    }
    const reason = describeFailure(result.message).message;
    announceNonBlocking(deps, captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed', error: reason };
  }

  const report = result.report;
  const reportOutcome = classifyCaptureReport(report);
  if (reportOutcome === 'failed') {
    const rawReason =
      Array.isArray(report?.failed) ?
        report.failed.find((item) => typeof item?.reason === 'string' && item.reason.trim())?.reason.trim()
      : '';
    const reason = rawReason ? describeFailure(rawReason).message : t('保存失败，请重试');
    announceNonBlocking(deps, captureFailureNotice(reason), reason, false, tabId);
    return { outcome: 'failed', report, error: reason };
  }
  if (reportOutcome === 'unknown') {
    const reason = t('桌面端没有确认保存结果，请稍后重试。');
    announceNonBlocking(
      deps,
      { kind: 'warn', title: t('保存结果未确认'), sub: reason },
      reason,
      false,
      tabId,
    );
    return { outcome: 'unknown', report, error: reason };
  }
  const warningNote = Array.from(
    new Set(
      (Array.isArray(report?.warnings) ? report.warnings : [])
        .map((item) => (typeof item === 'string' ? item.trim() : ''))
        .filter(Boolean),
    ),
  ).join('；');
  const existsNote = [baseDegradationNote, warningNote].filter(Boolean).join(' ');
  if (reportOutcome === 'exists') {
    const detail = `${t('内容已经在库里，没有重复保存。')}${existsNote ? ` ${existsNote}` : ''}`;
    if (options.deferSuccess) return { outcome: 'exists', report, ...baseDegradedFields };
    announceNonBlocking(
      deps,
      captureSuccessNotice(t('已在库中'), detail),
      `${label}：${detail}`,
      true,
      tabId,
    );
    return { outcome: 'exists', report, ...baseDegradedFields };
  }
  const savedNote = [savedDegradationNote, warningNote].filter(Boolean).join(' ');
  if (options.deferSuccess) return { outcome: 'saved', report, ...savedDegradedFields };
  const detail = `${captureReportMessage(label, report!)}。${savedNote ? ` ${savedNote}` : ''}`;
  const noticeSub = tf('{0}，可在桌面端收件箱查看。', captureReportCounts(report!, ' · '));
  // tabId 必须透传：否则原网页上 sticky 的「正在保存」提示不会被结果覆盖。
  announceNonBlocking(
    deps,
    captureSuccessNotice(label, savedNote ? `${noticeSub} ${savedNote}` : noticeSub),
    detail,
    true,
    tabId,
  );
  return { outcome: 'saved', report, ...savedDegradedFields };
}
