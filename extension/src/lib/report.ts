import { tf } from './i18n';
/**
 * 保存结果的通用数量文案：「新增 N」「重复 N」「失败 N」，供提示卡与后台通知共用。
 */

import type { CaptureReport } from './types';

/** 各类保存结果开头共用的数量项：「新增 N」始终列出，「重复 N」非 0 才列 */
function acceptedCounts(report: CaptureReport): string[] {
  const parts = [tf('新增 {0}', report.accepted)];
  if (report.duplicates > 0) parts.push(tf('重复 {0}', report.duplicates));
  return parts;
}

/** 保存结果的通用数量项（图片、文章通用）：「新增 N」，非 0 时再加「重复 N」「失败 N」 */
export function captureReportCounts(report: CaptureReport, joiner = '，'): string {
  const parts = acceptedCounts(report);
  if (report.failed.length > 0) parts.push(tf('失败 {0}', report.failed.length));
  return parts.join(joiner);
}

/** 保存结果文案（图片、文章通用）：「label：新增 N，重复 N，失败 N」 */
export function captureReportMessage(label: string, report: CaptureReport, joiner = '，'): string {
  return `${label}：${captureReportCounts(report, joiner)}`;
}


export type CaptureReportOutcome = 'saved' | 'exists' | 'failed' | 'unknown';

/**
 * 按真实捕获报告判定单次入库结果：
 * - 有新增 → saved；
 * - 没有新增但有失败 → failed（不能声称成功）；
 * - 没有新增但有重复 → exists（已在库中，未重复保存）；
 * - 其余（含字段缺失/非法、全 0）→ unknown（HTTP 200 不等于已入库）。
 */
export function classifyCaptureReport(
  report: CaptureReport | null | undefined,
): CaptureReportOutcome {
  if (!report || typeof report !== 'object') return 'unknown';
  const { accepted, duplicates, failed } = report;
  if (
    typeof accepted !== 'number' ||
    !Number.isFinite(accepted) ||
    accepted < 0 ||
    typeof duplicates !== 'number' ||
    !Number.isFinite(duplicates) ||
    duplicates < 0 ||
    !Array.isArray(failed)
  ) {
    return 'unknown';
  }
  if (accepted > 0) return 'saved';
  if (failed.length > 0) return 'failed';
  if (duplicates > 0) return 'exists';
  return 'unknown';
}
