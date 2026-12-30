import { t } from './i18n';
/**
 * 把原始错误（英文堆栈、HTTP 状态、fetch 异常）翻成用户能直接看懂的中文。
 * UI 里只展示这里的结果，原始文本只用于控制台调试。
 */

export interface FailureCopy {
  /** 一句话说明失败原因（中文，不含堆栈） */
  message: string;
  /** 是否建议「改存精选图片」 */
  suggestImages: boolean;
}

const MAX_DETAIL = 120;

function stripStack(raw: string): string {
  return raw
    .replace(/^\s*at\s+.*$/gm, '')
    .replace(/\b(?:TypeError|Error|DOMException|NetworkError|AbortError):?\s*/g, '')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, MAX_DETAIL);
}

function mostlyAscii(raw: string): boolean {
  const letters = raw.replace(/[^\p{L}]/gu, '');
  if (letters.length === 0) return true;
  const cjk = (letters.match(/[\u3400-\u9fff]/g) ?? []).length;
  return cjk / letters.length < 0.2;
}

export function describeFailure(raw: unknown): FailureCopy {
  const text = typeof raw === 'string' ? raw : raw instanceof Error ? raw.message : String(raw ?? '');
  const detail = stripStack(text);
  const lower = detail.toLowerCase();

  if (/extension_incompatible|extension version is too old|插件版本过低/.test(lower)) {
    return { message: t('插件版本过低，暂时无法剪藏，请更新浏览器插件。'), suggestImages: false };
  }

  if (/modern_preview_required|preview_required|preview_unavailable/.test(lower)) {
    return {
      message: t('当前浏览器无法为这张 AVIF/HEIC 原图生成预览，未能保存；请更新浏览器或先保存页面上可用的其他版本。'),
      suggestImages: true,
    };
  }

  if (/modern_preview_invalid|preview_invalid|bad_preview/.test(lower)) {
    return {
      message: t('AVIF/HEIC 的预览图无效，未能保存。'),
      suggestImages: true,
    };
  }

  if (
    /16\s*mb|体积|过大|大小限制|超出限制|限额|too large|too_large|payload too large|limit exceeded|exceeds? (?:the )?limit|maximum size/.test(
      lower,
    )
  ) {
    return {
      message: t('这页内容超过单次上限，本次没有保存；可以切到「页面图片」挑选部分图片保存。'),
      suggestImages: true,
    };
  }

  if (/403|401|forbidden|unauthorized|denied|防盗链|referer/.test(lower)) {
    return {
      message: t('原网页拒绝了这次图片访问（可能需要登录或稍后再试），可以稍后重试或只保存其中几张。'),
      suggestImages: true,
    };
  }

  if (/enotfound|econnrefused|network|failed to fetch|fetch failed|连接中断|socket|offline/.test(lower)) {
    return { message: t('网络连接中断，内容没有发出去。请确认网络或桌面端状态后重试。'), suggestImages: false };
  }

  if (/timeout|timed out|超时|etimedout/.test(lower)) {
    return { message: t('这次保存等待超时，桌面端可能正忙。稍等几秒后可以重试。'), suggestImages: false };
  }

  if (/defuddle|no article|无法提取|提取失败|empty article|no content/.test(lower)) {
    return {
      message: t('没能从这个页面识别出正文，可以换一篇普通文章页再试，或改用「页面图片」保存。'),
      suggestImages: true,
    };
  }

  if (/not found|404/.test(lower)) {
    return { message: t('桌面端找不到这个接口，可能是版本过旧。更新 Fullfold 后重试。'), suggestImages: false };
  }

  if (/quota|storage|配额/.test(lower)) {
    return { message: t('浏览器本地存储空间不足，先同步或清理离线队列再重试。'), suggestImages: false };
  }

  if (!detail) {
    return { message: t('操作没能完成，请再试一次。'), suggestImages: false };
  }

  // 兜底：原始信息是英文堆栈时不直接展示给用户
  if (mostlyAscii(detail)) {
    return { message: t('操作没能完成，请再试一次；若一直失败，可以先把需要的图片单独保存。'), suggestImages: true };
  }

  return { message: detail, suggestImages: false };
}
