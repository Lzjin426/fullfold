/**
 * 三类网页剪藏模板的统一入口：按商品 → 选型 → 表格的顺序做保守识别，
 * 任一环节证据不足都返回 `null`，调用方保持普通正文与快照。
 */
import { collectTableContext } from './dom';
import { validateTemplateLimits } from './limits';
import { extractProductTemplate } from './product';
import { extractSelectionTemplate } from './selection';
import { extractTableTemplate } from './table';
import { parsePrimaryTable } from './tableParse';
import type { ClipTemplate } from './types';

export * from './types';
export { validateTemplateLimits } from './limits';
export { extractProductTemplate } from './product';
export { extractSelectionTemplate, detectSelectionLayout, hasComparisonSignal } from './selection';
export { extractTableTemplate } from './table';
export { collectProductAttributes } from './product';
export { parsePrimaryTable, parseTableDom, findPrimaryTable } from './tableParse';
export { collectTableContext, blockText, cleanText, pageTitleText } from './dom';

export function extractClipTemplate(
  doc: Document,
  pageUrl: string,
): ClipTemplate | null {
  try {
    const finalize = (candidate: ClipTemplate | null): ClipTemplate | null =>
      candidate && validateTemplateLimits(candidate) ? candidate : null;
    const product = extractProductTemplate(doc, pageUrl);
    if (product) return finalize(product);
    const parsed = parsePrimaryTable(doc);
    if (!parsed) return null;
    const ctx = collectTableContext(parsed.table, doc);
    const selection = extractSelectionTemplate(doc, parsed, ctx);
    if (selection) return finalize(selection);
    return finalize(extractTableTemplate(doc, parsed, ctx));
  } catch {
    return null;
  }
}

/** 模板里需要随文章载荷本地化下载的图片地址（当前只有商品模板含图）。 */
export function templateImageUrls(template: ClipTemplate | null | undefined): string[] {
  if (!template || template.kind !== 'product') return [];
  const out: string[] = [];
  for (const image of template.images) {
    const url = image.url.trim();
    if (url && !out.includes(url)) out.push(url);
  }
  return out;
}
