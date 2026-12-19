/**
 * 挑图画廊纯逻辑：过滤小图标/追踪像素、按最小边筛选、去重、多选/反选。
 */
import type { CollectedPageImage } from './collect';

/** 默认「仅高清图」的最小边阈值（CSS 像素）。 */
export const GALLERY_HD_MIN_EDGE = 400;
/** 画廊最大展示数量，防止极端页面卡顿。 */
export const GALLERY_MAX_ITEMS = 120;

function stripHash(url: string): string {
  const at = url.indexOf('#');
  return at >= 0 ? url.slice(0, at) : url;
}

/** 追踪像素 / 极小图标一律不算可挑图片。 */
export function isJunkGalleryImage(image: CollectedPageImage): boolean {
  const w = Math.max(0, image.width || 0);
  const h = Math.max(0, image.height || 0);
  if (w > 0 && h > 0 && w <= 2 && h <= 2) return true;
  if (w > 0 && h > 0 && Math.max(w, h) < 48) return true;
  return false;
}

/** 图片最长边像素（未知尺寸返回 0）。 */
export function imageLongEdge(image: CollectedPageImage): number {
  return Math.max(Math.max(0, image.width || 0), Math.max(0, image.height || 0));
}

function imageArea(image: CollectedPageImage): number {
  return Math.max(0, image.width || 0) * Math.max(0, image.height || 0);
}

/**
 * 过滤并去重页面图片：
 * - 过滤 1×1 追踪像素与极小图标；
 * - `minEdge > 0` 时只保留已知尺寸且最长边 ≥ minEdge 的图片；
 * - `minEdge === 0`（全部图片）保留未知尺寸的图片，便于用户自己判断；
 * - 按 URL（去锚点）去重，重复项保留面积/信息更完整的那条。
 */
export function filterGalleryImages(
  images: CollectedPageImage[],
  minEdge: number,
  limit: number = GALLERY_MAX_ITEMS,
): CollectedPageImage[] {
  const byUrl = new Map<string, CollectedPageImage>();
  for (const raw of images) {
    const url = stripHash((raw.url ?? '').trim());
    if (!url) continue;
    if (isJunkGalleryImage(raw)) continue;
    const edge = imageLongEdge(raw);
    if (minEdge > 0 && (edge === 0 || edge < minEdge)) continue;
    const normalized: CollectedPageImage = { ...raw, url };
    const existing = byUrl.get(url);
    if (!existing) {
      byUrl.set(url, normalized);
      if (byUrl.size >= limit) break;
      continue;
    }
    if (imageArea(normalized) > imageArea(existing)) {
      byUrl.set(url, {
        ...existing,
        width: normalized.width,
        height: normalized.height,
        previewUrl: normalized.previewUrl ?? existing.previewUrl,
        alt: existing.alt || normalized.alt,
        caption: existing.caption || normalized.caption,
      });
    } else if (!existing.alt && normalized.alt) {
      existing.alt = normalized.alt;
    }
  }
  return [...byUrl.values()];
}

export function toggleGallerySelection(
  selected: ReadonlySet<string>,
  url: string,
): Set<string> {
  const next = new Set(selected);
  if (next.has(url)) next.delete(url);
  else next.add(url);
  return next;
}

export function selectAllGalleryVisible(visible: CollectedPageImage[]): Set<string> {
  return new Set(visible.map((image) => image.url));
}

export function clearGallerySelection(): Set<string> {
  return new Set();
}

/** 反选：当前可见项里没选中的选中、选中的取消；不可见项的选择状态保持不动并清理失效项。 */
export function invertGallerySelection(
  selected: ReadonlySet<string>,
  visible: CollectedPageImage[],
): Set<string> {
  const visibleUrls = new Set(visible.map((image) => image.url));
  const next = new Set<string>();
  for (const url of selected) {
    if (!visibleUrls.has(url)) next.add(url);
  }
  for (const url of visibleUrls) {
    if (!selected.has(url)) next.add(url);
  }
  return next;
}

export function allGalleryVisibleSelected(
  selected: ReadonlySet<string>,
  visible: CollectedPageImage[],
): boolean {
  return visible.length > 0 && visible.every((image) => selected.has(image.url));
}

export function selectedGalleryImages(
  images: CollectedPageImage[],
  selected: ReadonlySet<string>,
): CollectedPageImage[] {
  return images.filter((image) => selected.has(image.url));
}

/** 弹窗内联快选槽位上限（3 × 3）。 */
export const QUICK_PICK_LIMIT = 9;

/**
 * 内联快选候选：只过滤追踪像素/极小图标并去重，按出现顺序取前 9 张；
 * 不限「仅高清图」，尺寸未知但非垃圾的图片也保留，是否保存完全由用户勾选决定。
 */
export function quickPickImages(
  images: CollectedPageImage[],
  limit: number = QUICK_PICK_LIMIT,
): CollectedPageImage[] {
  if (limit <= 0) return [];
  return filterGalleryImages(images, 0, limit);
}
