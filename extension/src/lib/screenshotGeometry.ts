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

export interface VisualViewportFrame {
  scale: number;
  width: number;
  height: number;
  offsetLeft: number;
  offsetTop: number;
}

export interface CropScaleInput {
  /** CSS 像素矩形（相对布局视口左上角）。 */
  rect: Rect;
  /** 视口 CSS 尺寸（普通视口回退值）。 */
  viewportCssWidth: number;
  viewportCssHeight: number;
  /** captureVisibleTab 返回的位图尺寸（设备像素）。 */
  imageWidth: number;
  imageHeight: number;
  /** 捏合缩放时的实际可视区域与偏移；普通视口可缺省。 */
  visualViewport?: Partial<VisualViewportFrame> | null;
  /** 也可直接传快照或平铺的视觉视口字段。 */
  captureSpace?: ViewportSnapshot;
  visualViewportScale?: number;
  visualViewportWidth?: number;
  visualViewportHeight?: number;
  visualViewportOffsetLeft?: number;
  visualViewportOffsetTop?: number;
  /** 快照是否具备完整可信的视觉视口字段；false 时拒绝猜测裁切。 */
  visualViewportTrusted?: boolean;
}

function cropUncertain(): never {
  throw new RangeError('crop-geometry-uncertain');
}

function finitePositive(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value > 0;
}

/**
 * 把 CSS 选区映射到截图位图像素并裁切到图像范围。
 *
 * 捏合缩放时，截图位图对应的是浏览器当前实际可视区域（visualViewport），
 * 而不是完整布局视口：从选区坐标减去可视区域偏移，再按“位图像素 / 可视尺寸”
 * 映射。元数据缺失或自相矛盾时抛错拒绝裁切，宁可不裁也不裁错区域。
 */
export function computeCropRect(input: CropScaleInput): PixelRect {
  const { rect, viewportCssWidth, viewportCssHeight, imageWidth, imageHeight } = input;
  if (
    !finitePositive(viewportCssWidth) ||
    !finitePositive(viewportCssHeight) ||
    !finitePositive(imageWidth) ||
    !finitePositive(imageHeight) ||
    !Number.isFinite(rect.x) ||
    !Number.isFinite(rect.y) ||
    !Number.isFinite(rect.width) ||
    !Number.isFinite(rect.height) ||
    rect.width <= 0 ||
    rect.height <= 0
  ) {
    cropUncertain();
  }
  const captureSpace = input.captureSpace;
  const trusted =
    input.visualViewportTrusted !== undefined ? input.visualViewportTrusted : captureSpace?.visualViewportTrusted;
  if (trusted === false) cropUncertain();

  let scale = 1;
  let visibleWidth = viewportCssWidth;
  let visibleHeight = viewportCssHeight;
  let offsetLeft = 0;
  let offsetTop = 0;
  const frame: Partial<VisualViewportFrame> | null | undefined =
    captureSpace ?
      {
        scale: captureSpace.visualViewportScale,
        width: captureSpace.visualViewportWidth,
        height: captureSpace.visualViewportHeight,
        offsetLeft: captureSpace.visualViewportOffsetLeft,
        offsetTop: captureSpace.visualViewportOffsetTop,
      }
    : input.visualViewport &&
        (input.visualViewportScale === undefined &&
          input.visualViewportWidth === undefined &&
          input.visualViewportHeight === undefined &&
          input.visualViewportOffsetLeft === undefined &&
          input.visualViewportOffsetTop === undefined)
      ? input.visualViewport
      : input.visualViewportScale === undefined &&
          input.visualViewportWidth === undefined &&
          input.visualViewportHeight === undefined &&
          input.visualViewportOffsetLeft === undefined &&
          input.visualViewportOffsetTop === undefined
        ? null
        : {
            scale: input.visualViewportScale,
            width: input.visualViewportWidth,
            height: input.visualViewportHeight,
            offsetLeft: input.visualViewportOffsetLeft,
            offsetTop: input.visualViewportOffsetTop,
          };
  if (frame !== undefined && frame !== null) {
    scale = frame.scale === undefined ? 1 : frame.scale;
    offsetLeft = frame.offsetLeft === undefined ? 0 : frame.offsetLeft;
    offsetTop = frame.offsetTop === undefined ? 0 : frame.offsetTop;
    if (
      !finitePositive(scale) ||
      !Number.isFinite(offsetLeft) ||
      !Number.isFinite(offsetTop)
    ) {
      cropUncertain();
    }
    const zoomed = Math.abs(scale - 1) > 0.01 || Math.abs(offsetLeft) > 0.01 || Math.abs(offsetTop) > 0.01;
    if (frame.width === undefined || frame.height === undefined) {
      if (zoomed) cropUncertain();
    } else {
      if (!finitePositive(frame.width) || !finitePositive(frame.height)) cropUncertain();
      visibleWidth = frame.width;
      visibleHeight = frame.height;
    }
  }

  const zoomed = Math.abs(scale - 1) > 0.01 || Math.abs(offsetLeft) > 0.01 || Math.abs(offsetTop) > 0.01;
  if (zoomed) {
    // 可见区域在布局视口中的尺寸应与缩放倍率一致；允许滚动条带来的少量差异。
    const tolX = Math.max(2, viewportCssWidth * 0.03);
    const tolY = Math.max(2, viewportCssHeight * 0.03);
    const boundTol = 2;
    if (
      Math.abs(visibleWidth * scale - viewportCssWidth) > tolX ||
      Math.abs(visibleHeight * scale - viewportCssHeight) > tolY ||
      offsetLeft < -boundTol ||
      offsetTop < -boundTol ||
      offsetLeft + visibleWidth > viewportCssWidth + boundTol ||
      offsetTop + visibleHeight > viewportCssHeight + boundTol
    ) {
      cropUncertain();
    }
  } else {
    // 普通 1x 视口保持既有布局视口映射，避免滚动条取整差异改变旧行为。
    visibleWidth = viewportCssWidth;
    visibleHeight = viewportCssHeight;
    offsetLeft = 0;
    offsetTop = 0;
  }

  const scaleX = imageWidth / visibleWidth;
  const scaleY = imageHeight / visibleHeight;
  const rawLeft = (rect.x - offsetLeft) * scaleX;
  const rawTop = (rect.y - offsetTop) * scaleY;
  const rawRight = (rect.x + rect.width - offsetLeft) * scaleX;
  const rawBottom = (rect.y + rect.height - offsetTop) * scaleY;
  if (
    !Number.isFinite(rawLeft) ||
    !Number.isFinite(rawTop) ||
    !Number.isFinite(rawRight) ||
    !Number.isFinite(rawBottom) ||
    !(rawRight > 0 && rawLeft < imageWidth && rawBottom > 0 && rawTop < imageHeight)
  ) {
    cropUncertain();
  }
  const left = Math.max(0, Math.min(imageWidth, Math.round(rawLeft)));
  const top = Math.max(0, Math.min(imageHeight, Math.round(rawTop)));
  const right = Math.max(0, Math.min(imageWidth, Math.round(rawRight)));
  const bottom = Math.max(0, Math.min(imageHeight, Math.round(rawBottom)));
  if (right <= left || bottom <= top) cropUncertain();
  return { x: left, y: top, width: right - left, height: bottom - top };
}


/** 发起选区/截图时刻的视口坐标系快照（CSS 像素 + 滚动/缩放/DPR + 视觉视口）。 */
export interface ViewportSnapshot {
  viewportWidth: number;
  viewportHeight: number;
  scrollX: number;
  scrollY: number;
  devicePixelRatio: number;
  visualViewportScale: number;
  visualViewportWidth: number;
  visualViewportHeight: number;
  visualViewportOffsetLeft: number;
  visualViewportOffsetTop: number;
  /** visualViewport 对象存在时，缩放/宽高/偏移字段是否完整有效。 */
  visualViewportTrusted?: boolean;
}

export interface ViewportSnapshotSource {
  innerWidth?: number;
  innerHeight?: number;
  scrollX?: number;
  scrollY?: number;
  devicePixelRatio?: number;
  visualViewport?: {
    scale?: number;
    width?: number;
    height?: number;
    offsetLeft?: number;
    offsetTop?: number;
  } | null;
}

function finiteOr(value: unknown, fallback: number): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}

/** 读取当前视口坐标系；滚动、窗口尺寸、浏览器缩放或双指缩放变化都会改变快照。 */
export function readViewportSnapshot(win?: ViewportSnapshotSource): ViewportSnapshot {
  const source = win ?? ((typeof window !== 'undefined' ? window : {}) as ViewportSnapshotSource);
  const width = Math.max(1, finiteOr(source.innerWidth, 1));
  const height = Math.max(1, finiteOr(source.innerHeight, 1));
  const visual = source.visualViewport;
  const hasVisual = visual !== null && typeof visual === 'object';
  const numericFrameKeys = ['scale', 'width', 'height', 'offsetLeft', 'offsetTop'] as const;
  const visualViewportTrusted =
    !hasVisual ||
    numericFrameKeys.every(
      (key) =>
        typeof (visual as Record<string, unknown> | undefined)?.[key] === 'number' &&
        Number.isFinite((visual as Record<string, unknown>)[key] as number),
    );
  return {
    viewportWidth: width,
    viewportHeight: height,
    scrollX: finiteOr(source.scrollX, 0),
    scrollY: finiteOr(source.scrollY, 0),
    devicePixelRatio: Math.max(0.01, finiteOr(source.devicePixelRatio, 1)),
    visualViewportScale: Math.max(0.01, finiteOr(visual?.scale, 1)),
    visualViewportWidth: Math.max(1, finiteOr(visual?.width, width)),
    visualViewportHeight: Math.max(1, finiteOr(visual?.height, height)),
    visualViewportOffsetLeft: finiteOr(visual?.offsetLeft, 0),
    visualViewportOffsetTop: finiteOr(visual?.offsetTop, 0),
    visualViewportTrusted,
  };
}

/** 两个视口快照是否仍在同一坐标系（浮点容差 0.01px，避免误丢有效选区）。 */
export function viewportSnapshotsEqual(a: ViewportSnapshot, b: ViewportSnapshot): boolean {
  const eps = 0.01;
  return (
    Math.abs(a.viewportWidth - b.viewportWidth) <= eps &&
    Math.abs(a.viewportHeight - b.viewportHeight) <= eps &&
    Math.abs(a.scrollX - b.scrollX) <= eps &&
    Math.abs(a.scrollY - b.scrollY) <= eps &&
    Math.abs(a.devicePixelRatio - b.devicePixelRatio) <= eps &&
    Math.abs(a.visualViewportScale - b.visualViewportScale) <= eps &&
    Math.abs(a.visualViewportWidth - b.visualViewportWidth) <= eps &&
    Math.abs(a.visualViewportHeight - b.visualViewportHeight) <= eps &&
    Math.abs(a.visualViewportOffsetLeft - b.visualViewportOffsetLeft) <= eps &&
    Math.abs(a.visualViewportOffsetTop - b.visualViewportOffsetTop) <= eps &&
    (a.visualViewportTrusted !== false) === (b.visualViewportTrusted !== false)
  );
}
