import { t } from './i18n';
import type { CapturePayload, CaptureReport, ImagesCapturePayload } from './types';
import { classifyCaptureReport } from './report';

/**
 * 离线策略是纯函数：桌面端未开 / 未选库 / 5xx 原地保留；请求格式错误等不可恢复项
 * 才移入可见失败列表。回归背景：旧实现会静默丢掉 4xx 与超出 20 条的最旧记录。
 */

export function isRetryLater(code: string): boolean {
  return (
    code === 'not_running' ||
    code === 'network_error' ||
    code === 'no_library' ||
    code === 'unavailable' ||
    code === 'server_error'
  );
}

/** 不可恢复：保留元数据进失败列表，等用户手动重存，绝不悄悄消失。 */
export function isPermanentFailure(code: string): boolean {
  return !isRetryLater(code) && code !== 'unauthorized';
}


/** 单条离线载荷根据真实报告拆分后的处理计划。 */
export interface OfflineReportFailure {
  url: string;
  reason: string;
}

export type OfflineReportPlan =
  | {
      status: 'resolved';
      outcome: 'saved' | 'exists';
      failures: OfflineReportFailure[];
    }
  | {
      status: 'partial';
      outcome: 'saved' | 'exists';
      residual: CapturePayload;
      failures: OfflineReportFailure[];
      reason: string;
    }
  | {
      status: 'failed';
      residual: CapturePayload;
      failures: OfflineReportFailure[];
      reason: string;
    }
  | {
      status: 'unknown';
      residual: CapturePayload;
      reason: string;
    };

/** 连续失败/未确认达到该次数后转人工重试，避免自动闹钟无限循环。 */
export const OFFLINE_REPORT_AUTO_RETRIES = 3;

function normalizeFailures(report: CaptureReport): OfflineReportFailure[] {
  return (Array.isArray(report.failed) ? report.failed : []).map((item) => ({
    url: typeof item?.url === 'string' ? item.url : '',
    reason:
      typeof item?.reason === 'string' && item.reason.trim().length > 0
        ? item.reason.trim()
        : 'unknown_error',
  }));
}

/** 把失败条目压成可展示的原因文本（保留每条的原因，去重）。 */
export function offlineFailureReason(failures: OfflineReportFailure[]): string {
  const seen = new Set<string>();
  const parts: string[] = [];
  for (const failure of failures) {
    const part = failure.url ? `${failure.url}：${failure.reason}` : failure.reason;
    if (seen.has(part)) continue;
    seen.add(part);
    parts.push(part);
  }
  return parts.join('；');
}

/**
 * 按真实 CaptureReport 决定离线队列条目怎么处理：
 * - 仅全部确认 saved/exists 且无失败项才整体移除；
 * - 图片批量混合结果只保留失败图片作为残余载荷，绝不重发已入库项；
 * - 文章已入库但个别配图失败：文章视为完成，失败项交由失败记录保留原因；
 * - 全失败保留可重试载荷与失败原因；全零/畸形报告保留待确认。
 */
function incompleteReason(failures: OfflineReportFailure[]): string {
  return failures.length > 0
    ? offlineFailureReason(failures)
    : t('桌面端没有确认保存结果，请稍后重试。');
}

/**
 * 图片载荷逐项对账：
 * - 报告总数与载荷长度一致时，仅失败 URL 对应项留在残余载荷；
 * - 回传不完整（确认数少于非失败项）时，按载荷顺序扣掉已确认项，保留失败项
 *   和所有未确认项，既不丢未确认图片，也不重发已确认成功项；
 * - 失败 URL 对不上任何载荷项、或计数自相矛盾时，不假装完成，保留待确认载荷。
 */
function planImageCapture(
  payload: ImagesCapturePayload,
  report: CaptureReport,
  failures: OfflineReportFailure[],
): OfflineReportPlan {
  const images = payload.images;
  const total = images.length;
  const confirmed = report.accepted + report.duplicates;
  const confirmedOutcome: 'saved' | 'exists' = report.accepted > 0 ? 'saved' : 'exists';
  if (!Array.isArray(images) || total === 0 || confirmed > total) {
    return { status: 'unknown', residual: payload, reason: incompleteReason(failures) };
  }
  if (failures.length === 0 && confirmed === total) {
    return { status: 'resolved', outcome: confirmedOutcome, failures: [] };
  }
  if (confirmed === 0) {
    return {
      status: 'failed',
      residual: payload,
      failures,
      reason: offlineFailureReason(failures),
    };
  }

  const matchedFailed = new Set<number>();
  const unmatchedFailures: OfflineReportFailure[] = [];
  for (const failure of failures) {
    let index = -1;
    for (let candidate = 0; candidate < images.length; candidate += 1) {
      if (!matchedFailed.has(candidate) && images[candidate]!.url === failure.url) {
        index = candidate;
        break;
      }
    }
    if (index >= 0) matchedFailed.add(index);
    else unmatchedFailures.push(failure);
  }
  const nonFailedIndices: number[] = [];
  for (let index = 0; index < total; index += 1) {
    if (!matchedFailed.has(index)) nonFailedIndices.push(index);
  }
  if (confirmed > nonFailedIndices.length) {
    // 报告声称成功子项多于实际非失败载荷项：无法逐项确定，保留待确认。
    return { status: 'unknown', residual: payload, reason: incompleteReason(failures) };
  }
  const confirmedIndices = new Set(nonFailedIndices.slice(0, confirmed));
  const retryImages = images.filter((_image, index) => {
    if (matchedFailed.has(index)) return true;
    return !confirmedIndices.has(index);
  });
  if (retryImages.length === 0) {
    if (unmatchedFailures.length === 0) {
      return { status: 'resolved', outcome: confirmedOutcome, failures };
    }
    // 有失败项对不上载荷、又没有可定位的残余项：不假装完成，整条保留待确认。
    return { status: 'unknown', residual: payload, reason: incompleteReason(failures) };
  }
  return {
    status: 'partial',
    outcome: confirmedOutcome,
    residual: { ...payload, images: retryImages },
    failures,
    reason: incompleteReason(failures),
  };
}

export function planOfflineCapture(
  payload: CapturePayload,
  report: CaptureReport | null | undefined,
): OfflineReportPlan {
  const outcome = classifyCaptureReport(report);
  if (!report || outcome === 'unknown') {
    return { status: 'unknown', residual: payload, reason: '' };
  }
  const failures = normalizeFailures(report);
  if (payload.kind === 'images') {
    return planImageCapture(payload, report, failures);
  }
  if (failures.length === 0) {
    if (outcome === 'saved' || outcome === 'exists') {
      return { status: 'resolved', outcome, failures: [] };
    }
    return { status: 'unknown', residual: payload, reason: '' };
  }
  const reason = offlineFailureReason(failures);
  const resolvedCount = report.accepted + report.duplicates;
  const confirmedOutcome: 'saved' | 'exists' = report.accepted > 0 ? 'saved' : 'exists';
  if (resolvedCount > 0) {
    // 文章主体已入库：个别配图失败留在失败记录，不整篇重发。
    return { status: 'resolved', outcome: confirmedOutcome, failures };
  }
  // accepted/duplicates 都为 0：没有任何子项被确认入库，整条原样保留等待重试。
  return { status: 'failed', residual: payload, failures, reason };
}
