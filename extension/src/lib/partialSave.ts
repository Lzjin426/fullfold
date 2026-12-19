import { t, tf } from './i18n';
import { describeFailure } from './errors';
import type { CollectedPageImage } from './collect';
import type { CaptureReport } from './types';

/**
 * 图片批量保存的逐项结果判定与重试计划（纯函数，弹窗 / 画廊 / 后台共用）。
 *
 * 桌面端 `/v1/capture` 对每张图片返回 `failed: [{url, reason}]`；这里只把
 * 能逐项对上的失败项作为可重试集合，绝不猜测、不重发已确认成功的图片。
 */

export type ImageSavePlanKind = 'complete' | 'partial' | 'failed' | 'unknown';

/** 逐项失败明细（原始 URL + 桥返回原因码/文案；仅用于结果卡展示与原因翻译）。 */
export interface ImageSaveFailure {
  url: string;
  reason: string;
}

/** 批量图片部分保存的结构化结果：供弹窗结果卡、页面内画廊与后台消息共用。 */
export interface PartialSaveInfo {
  savedCount: number;
  unsavedCount: number;
  accepted: number;
  duplicates: number;
  failedCount: number;
  retryable: boolean;
  retryImages: CollectedPageImage[];
  reason: string;
  /** 与桥返回的失败项一一对应的原始明细（旧桥缺失时为空数组）。 */
  failures?: ImageSaveFailure[];
}

export interface ImageSavePlan {
  kind: ImageSavePlanKind;
  total: number;
  accepted: number;
  duplicates: number;
  /** 已确认入库（新增 + 已存在）数量。 */
  savedCount: number;
  /** 未保存在库中的数量；仅 complete 为 0、partial 为逐项对账后的失败数。 */
  unsavedCount: number;
  failedCount: number;
  /** 仅在每个失败项都能唯一对应到原始已选图片时为 true。 */
  retryable: boolean;
  /** 与原始选择同模型的失败项（顺序与原始请求一致），可直接作为下一次保存的输入。 */
  retryImages: CollectedPageImage[];
  /** 面向用户的第一条失败原因（无则空串）。 */
  reason: string;
  /** 逐项失败明细（原始原因；空原因保留空串由展示层回退安全文案）。 */
  failures: ImageSaveFailure[];
}

function normalizeCount(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? Math.floor(value) : -1;
}

function normalizeFailure(raw: unknown): ImageSaveFailure {
  if (typeof raw !== 'object' || raw === null) return { url: '', reason: '' };
  const record = raw as { url?: unknown; reason?: unknown };
  return {
    url: typeof record.url === 'string' ? record.url : '',
    reason: typeof record.reason === 'string' ? record.reason.trim() : '',
  };
}

/** 把桌面端 / 扩展的图片失败码整理成用户看得懂的一句话。 */
export function describeImageFailureReason(raw: unknown): string {
  const cleaned = typeof raw === 'string' ? raw.trim() : '';
  if (!cleaned) return t('图片未读取完整');
  const lower = cleaned.toLowerCase();
  if (/modern_preview|preview_required|preview_unavailable|preview_invalid/.test(lower)) {
    return describeFailure(cleaned).message;
  }
  if (/401|403|forbidden|denied|防盗链|referer/.test(lower)) {
    return t('原网页拒绝了这次图片访问（可能需要登录或稍后再试）');
  }
  if (/404|not found/.test(lower)) {
    return t('图片地址无效或已失效（可能需要登录或稍后再试）');
  }
  if (/http_5\d\d|bad gateway|gateway|unavailable|服务不可用/.test(lower)) {
    return t('图片服务器暂时不可用');
  }
  if (/network|failed to fetch|fetch failed|timeout|timed out|连接|超时/.test(lower)) {
    return t('网络连接中断，图片未读取完整');
  }
  if (/too_large|budget_exceeded|体积|过大|超出/.test(lower)) {
    return t('图片体积过大，未随本次保存读取');
  }
  if (/empty_body|not_image|read_error|unsupported_image|bad_url|bad_data_url|unsupported_scheme/.test(lower)) {
    return t('图片未读取完整');
  }
  if (/[㐀-鿿]/.test(cleaned)) return describeFailure(cleaned).message;
  return t('图片未读取完整');
}

/**
 * 失败项 → 原始已选图片的唯一映射。
 *
 * 只有失败 URL 在本次请求里唯一出现、且每个失败项互不重复时才返回列表；
 * 重复 URL、缺失 URL、对不上的失败项都返回空数组（调用方据此关闭自动重试）。
 */
function matchUniqueRetryImages(
  attempted: ReadonlyArray<CollectedPageImage>,
  failures: ReadonlyArray<{ url: string; reason: string }>,
): CollectedPageImage[] {
  if (failures.length === 0) return [];
  const occurrences = new Map<string, number>();
  for (const image of attempted) {
    occurrences.set(image.url, (occurrences.get(image.url) ?? 0) + 1);
  }
  const failedUrls = new Set<string>();
  for (const failure of failures) {
    if (!failure.url || (occurrences.get(failure.url) ?? 0) !== 1 || failedUrls.has(failure.url)) {
      return [];
    }
    failedUrls.add(failure.url);
  }
  const matched = attempted.filter((image) => failedUrls.has(image.url));
  return matched.length === failures.length ? matched : [];
}

export function planImagesSaveResult(
  attemptedImages: ReadonlyArray<CollectedPageImage>,
  report: CaptureReport | null | undefined,
): ImageSavePlan {
  const total = attemptedImages.length;
  const empty = (kind: ImageSavePlanKind): ImageSavePlan => ({
    kind,
    total,
    accepted: 0,
    duplicates: 0,
    savedCount: 0,
    unsavedCount: total,
    failedCount: 0,
    retryable: false,
    retryImages: [],
    reason: '',
    failures: [],
  });
  if (!report || typeof report !== 'object' || total === 0) return empty('unknown');
  const accepted = normalizeCount(report.accepted);
  const duplicates = normalizeCount(report.duplicates);
  const rawFailures = Array.isArray(report.failed) ? report.failed : [];
  const failures = rawFailures.map(normalizeFailure);
  const failedCount = failures.length;
  const savedCount = accepted + duplicates;
  if (accepted < 0 || duplicates < 0 || savedCount > total) return empty('unknown');
  const reason =
    failures.map((failure) => describeImageFailureReason(failure.reason)).find(Boolean) ?? '';

  if (savedCount === total) {
    return failedCount === 0
      ? {
          kind: 'complete',
          total,
          accepted,
          duplicates,
          savedCount,
          unsavedCount: 0,
          failedCount: 0,
          retryable: false,
          retryImages: [],
          reason: '',
          failures: [],
        }
      : {
          ...empty('unknown'),
          accepted,
          duplicates,
          savedCount,
          failedCount,
          reason,
          failures,
        };
  }

  if (savedCount === 0) {
    if (failedCount === total) {
      return {
        kind: 'failed',
        total,
        accepted,
        duplicates,
        savedCount: 0,
        unsavedCount: total,
        failedCount,
        retryable: false,
        retryImages: [],
        reason,
        failures,
      };
    }
    return {
      ...empty('unknown'),
      accepted,
      duplicates,
      failedCount,
      reason,
      failures,
    };
  }

  // 0 < savedCount < total：部分确认入库。
  // - 逐项失败数恰好补齐未确认名额且 URL 可唯一映射 → 可只重试失败项；
  // - 旧桥未给逐项失败 / 失败数少于未确认名额 / URL 对不上 → 仍如实展示
  //   已保存 N / 未保存 M，但 retryable=false，绝不把整批重新提交。
  const unsavedCount = total - savedCount;
  if (failedCount > unsavedCount) {
    return {
      ...empty('unknown'),
      accepted,
      duplicates,
      savedCount,
      failedCount,
      reason,
      failures,
    };
  }
  const retryImages =
    failedCount === unsavedCount ? matchUniqueRetryImages(attemptedImages, failures) : [];
  const retryable = failedCount > 0 && retryImages.length === failedCount;
  const partialReason = reason || (failedCount === 0 ? t('桌面端没有返回未保存图片的明细') : '');
  return {
    kind: 'partial',
    total,
    accepted,
    duplicates,
    savedCount,
    unsavedCount,
    failedCount,
    retryable,
    retryImages: retryable ? retryImages : [],
    reason: partialReason,
    failures,
  };
}

/** 部分保存结果的用户文案（弹窗结果卡与页面内画廊共用）。 */
export function partialSaveDetail(
  savedCount: number,
  unsavedCount: number,
  reason: string,
  retryable: boolean,
): string {
  const reasonLine = reason ? tf('未保存原因：{0}。', reason) : '';
  return retryable
    ? tf(
        '已保存 {0} 张，未保存 {1} 张。{2}请保留原网页，重试未保存的 {1} 张。',
        savedCount,
        unsavedCount,
        reasonLine,
      )
    : tf(
        '已保存 {0} 张，未保存 {1} 张。{2}请保留原网页，稍后重新选择未保存的图片。',
        savedCount,
        unsavedCount,
        reasonLine,
      );
}
