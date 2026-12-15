/**
 * 截图几何与长截图分段规划（纯函数，供 content script 与单测共用）。
 */

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PixelRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 两点归一化为正数矩形，并按边界裁切。 */
export function normalizeRect(x1: number, y1: number, x2: number, y2: number, bounds?: Rect): Rect {
  const left = Math.min(x1, x2);
  const top = Math.min(y1, y2);
  const right = Math.max(x1, x2);
  const bottom = Math.max(y1, y2);
  let rect: Rect = { x: left, y: top, width: right - left, height: bottom - top };
  if (bounds) rect = clampRectToBounds(rect, bounds);
  return rect;
}

export function clampRectToBounds(rect: Rect, bounds: Rect): Rect {
  const x = Math.max(bounds.x, Math.min(rect.x, bounds.x + bounds.width));
  const y = Math.max(bounds.y, Math.min(rect.y, bounds.y + bounds.height));
  const right = Math.max(x, Math.min(rect.x + rect.width, bounds.x + bounds.width));
  const bottom = Math.max(y, Math.min(rect.y + rect.height, bounds.y + bounds.height));
  return { x, y, width: right - x, height: bottom - y };
}

export function rectContainsPoint(rect: Rect, x: number, y: number): boolean {
  return x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height;
}

export type ResizeHandle = 'nw' | 'ne' | 'sw' | 'se';

/**
 * 四角微调：保持对角固定点不动，拖拽角跟随 dx/dy，最小尺寸 8px，并限制在边界内。
 */
export function resizeRectByHandle(
  rect: Rect,
  handle: ResizeHandle,
  dx: number,
  dy: number,
  bounds: Rect,
  minSize = 8,
): Rect {
  let left = rect.x;
  let top = rect.y;
  let right = rect.x + rect.width;
  let bottom = rect.y + rect.height;

  if (handle === 'nw' || handle === 'sw') left = Math.min(rect.x + dx, right - minSize);
  else right = Math.max(rect.x + rect.width + dx, left + minSize);
  if (handle === 'nw' || handle === 'ne') top = Math.min(rect.y + dy, bottom - minSize);
  else bottom = Math.max(rect.y + rect.height + dy, top + minSize);

  left = Math.max(bounds.x, left);
  top = Math.max(bounds.y, top);
  right = Math.min(bounds.x + bounds.width, right);
  bottom = Math.min(bounds.y + bounds.height, bottom);

  return {
    x: left,
    y: top,
    width: Math.max(minSize, right - left),
    height: Math.max(minSize, bottom - top),
  };
}

/** 方向键微调：在视口边界内移动选区。 */
export function nudgeRect(rect: Rect, dx: number, dy: number, bounds: Rect): Rect {
  const x = Math.max(bounds.x, Math.min(rect.x + dx, bounds.x + bounds.width - rect.width));
  const y = Math.max(bounds.y, Math.min(rect.y + dy, bounds.y + bounds.height - rect.height));
  return { ...rect, x, y };
}

export interface SnapCandidate {
  rect: Rect;
  /** 行内元素（span/a 等）通常太碎，优先吸附到外层块级节点。 */
  inline?: boolean;
}

/**
 * 智能吸附：从最内层元素链向外挑第一个「像内容块」的矩形：
 * 非行内、宽高均 ≥ minEdge；都不满足时退回链上面积最大的矩形；最后退回视口。
 */
export function pickSmartSnapRect(
  candidates: SnapCandidate[],
  bounds: Rect,
  minEdge = 24,
): Rect {
  for (const candidate of candidates) {
    if (candidate.inline) continue;
    if (candidate.rect.width >= minEdge && candidate.rect.height >= minEdge) {
      return clampRectToBounds(candidate.rect, bounds);
    }
  }
  let best: Rect | null = null;
  let bestArea = 0;
  for (const candidate of candidates) {
    const area = candidate.rect.width * candidate.rect.height;
    if (area > bestArea) {
      bestArea = area;
      best = candidate.rect;
    }
  }
  return best ? clampRectToBounds(best, bounds) : bounds;
}

export interface CropScaleInput {
  /** CSS 像素矩形（相对视口左上角）。 */
  rect: Rect;
  /** 视口 CSS 尺寸。 */
  viewportCssWidth: number;
  viewportCssHeight: number;
  /** captureVisibleTab 返回的位图尺寸（设备像素）。 */
  imageWidth: number;
  imageHeight: number;
}

/** 把 CSS 选区映射到截图位图像素并裁切到图像范围。 */
export function computeCropRect(input: CropScaleInput): PixelRect {
  const { rect, viewportCssWidth, viewportCssHeight, imageWidth, imageHeight } = input;
  const scaleX = viewportCssWidth > 0 ? imageWidth / viewportCssWidth : 1;
  const scaleY = viewportCssHeight > 0 ? imageHeight / viewportCssHeight : 1;
  const left = Math.max(0, Math.round(rect.x * scaleX));
  const top = Math.max(0, Math.round(rect.y * scaleY));
  const right = Math.min(imageWidth, Math.round((rect.x + rect.width) * scaleX));
  const bottom = Math.min(imageHeight, Math.round((rect.y + rect.height) * scaleY));
  const width = Math.max(1, right - left);
  const height = Math.max(1, bottom - top);
  return { x: left, y: top, width: Math.min(width, imageWidth), height: Math.min(height, imageHeight) };
}

export const FULL_PAGE_MAX_HEIGHT = 16000;
export const FULL_PAGE_MAX_SEGMENTS = 20;
/** 单张长截图输出像素上限（约 64MP），超出时等比缩小避免 canvas 内存爆掉。 */
export const OUTPUT_MAX_AREA_PIXELS = 64_000_000;
export const OUTPUT_MAX_SIDE_PIXELS = 32000;

export interface FullPageSegment {
  /** 第几段（0 起）。 */
  index: number;
  /** 应滚动到的目标 Y（会被浏览器夹到最大可滚动位置）。 */
  targetScrollY: number;
  /** 如果浏览器夹住了滚动位置，从截图顶部裁掉多少 CSS 像素。 */
  cropTopCss: number;
  /** 本段需要的高度（CSS 像素）。 */
  heightCss: number;
}

export interface FullPagePlan {
  totalHeightCss: number;
  /** 页面原始高度是否被上限截断。 */
  truncated: boolean;
  segments: FullPageSegment[];
}

/**
 * 规划整页长截图：每段滚动一个视口高度；最后一段不足一屏时从截图上沿裁掉
 * 「目标滚动位置 − 实际最大滚动位置」，保证拼接无重叠。
 */
export function planFullPageCapture(
  pageHeightCss: number,
  viewportHeightCss: number,
  options: { maxHeight?: number; maxSegments?: number } = {},
): FullPagePlan {
  const maxHeight = options.maxHeight ?? FULL_PAGE_MAX_HEIGHT;
  const maxSegments = options.maxSegments ?? FULL_PAGE_MAX_SEGMENTS;
  const viewport = Math.max(1, Math.floor(viewportHeightCss));
  const rawHeight = Math.max(viewport, Math.ceil(pageHeightCss));
  const cappedHeight = Math.min(rawHeight, Math.max(viewport, maxHeight));
  const maxScroll = Math.max(0, cappedHeight - viewport);
  const segments: FullPageSegment[] = [];
  for (let i = 0; i < maxSegments; i += 1) {
    const top = i * viewport;
    if (top >= cappedHeight) break;
    const heightCss = Math.min(viewport, cappedHeight - top);
    const targetScrollY = Math.min(top, maxScroll);
    const cropTopCss = Math.max(0, top - targetScrollY);
    segments.push({ index: i, targetScrollY, cropTopCss, heightCss });
  }
  return {
    totalHeightCss: cappedHeight,
    truncated: rawHeight > cappedHeight,
    segments,
  };
}

/** 输出画布按像素上限等比缩小后的缩放系数（≤1）。 */
export function outputScaleFor(width: number, height: number): number {
  if (width <= 0 || height <= 0) return 1;
  let scale = 1;
  if (width * height > OUTPUT_MAX_AREA_PIXELS) {
    scale = Math.min(scale, Math.sqrt(OUTPUT_MAX_AREA_PIXELS / (width * height)));
  }
  if (width > OUTPUT_MAX_SIDE_PIXELS) scale = Math.min(scale, OUTPUT_MAX_SIDE_PIXELS / width);
  if (height > OUTPUT_MAX_SIDE_PIXELS) scale = Math.min(scale, OUTPUT_MAX_SIDE_PIXELS / height);
  return Math.max(0.05, scale);
}
