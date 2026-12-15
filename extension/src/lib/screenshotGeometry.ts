/**
 * 区域截图几何（纯函数，供 content script 与单测共用）。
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
