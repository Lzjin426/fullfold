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
