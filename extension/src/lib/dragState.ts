/**
 * 拖拽存原图状态机（纯函数，供 content script 与单测共用）。
 *
 * 目标行为：只有从图片上开始的拖拽才会浮出投递胶囊；拖出胶囊边界、松手或取消时
 * 立即回到 idle，页面上零浮层残留。文字拖拽等普通拖拽永远保持 idle。
 */

export type DragPhase = 'idle' | 'armed' | 'over';

export type DragEvent =
  | { type: 'dragstart-image' }
  | { type: 'dragstart-other' }
  | { type: 'dock-enter' }
  | { type: 'dock-leave' }
  | { type: 'drop' }
  | { type: 'dragend' }
  | { type: 'cancel' };

export interface DragState {
  phase: DragPhase;
  /** 当前被拖拽图片的原始地址；仅 armed/over 时有值。 */
  url: string;
}

export function initialDragState(): DragState {
  return { phase: 'idle', url: '' };
}

/** 只有 armed/over 才显示投递胶囊。 */
export function dockVisible(state: DragState): boolean {
  return state.phase === 'armed' || state.phase === 'over';
}

/** 鼠标/拖拽悬在胶囊上时高亮「松手即存」。 */
export function dockHot(state: DragState): boolean {
  return state.phase === 'over';
}

export function reduceDragState(
  state: DragState,
  event: DragEvent,
  url = '',
): DragState {
  switch (event.type) {
    case 'dragstart-image':
      // 换了一张图重新拖拽：直接以新地址重新 armed。
      return url ? { phase: 'armed', url } : initialDragState();
    case 'dragstart-other':
      return initialDragState();
    case 'dock-enter':
      return state.phase === 'armed' ? { phase: 'over', url: state.url } : state;
    case 'dock-leave':
      return state.phase === 'over' ? { phase: 'armed', url: state.url } : state;
    case 'drop':
    case 'dragend':
    case 'cancel':
      return initialDragState();
    default:
      return state;
  }
}


/* ------------------------------------------------------------------ */
/* 第 3 版接收区定位（与指针解耦，只在起拖点右上方出现）                    */
/* ------------------------------------------------------------------ */

export const DROP_TARGET_WIDTH = 152;
export const DROP_TARGET_HEIGHT = 54;
export const DROP_TARGET_PAD = 14;
export const DROP_OFFSET_X = 112;
export const DROP_MIN_DISTANCE = 130;

export interface DropTargetLayout {
  left: number;
  top: number;
  width: number;
  height: number;
  /** 1 = 放在起点右侧，-1 = 翻到左侧。 */
  side: 1 | -1;
  /** true = 放在起点上方，false = 翻到下方。 */
  above: boolean;
  /** 缩放动画原点，指向靠近起拖点的一角。 */
  transformOrigin: string;
}

/**
 * 起拖后把接收区定在起点右上方：左下角相对起点右 112 / 上 66 像素，
 * 最近边缘距离约 130px；边缘空间不足时左右/上下翻转，窄窗按 pad 留边。
 * 位置只在起拖时算一次，之后不跟随鼠标移动。
 */
export function layoutDropTarget(
  startX: number,
  startY: number,
  viewportWidth: number,
  viewportHeight: number,
  width: number = DROP_TARGET_WIDTH,
  height: number = DROP_TARGET_HEIGHT,
  pad: number = DROP_TARGET_PAD,
): DropTargetLayout {
  const clamp = (value: number, min: number, max: number): number =>
    Math.max(min, Math.min(max, value));
  const vw = Math.max(1, viewportWidth);
  const vh = Math.max(1, viewportHeight);
  const w = Math.min(width, Math.max(1, vw - pad * 2));
  const h = Math.min(height, Math.max(1, vh - pad * 2));
  const maxLeft = Math.max(pad, vw - w - pad);
  const maxTop = Math.max(pad, vh - h - pad);
  const x = clamp(startX, 0, vw);
  const y = clamp(startY, 0, vh);
  const right = vw - pad - w - x;
  const left = x - pad - w;
  const up = y - pad - h;
  const down = vh - pad - h - y;
  const side: 1 | -1 = right >= DROP_OFFSET_X || right >= left ? 1 : -1;
  const dx = clamp(side === 1 ? right : left, 0, DROP_OFFSET_X);
  const rise = Math.sqrt(Math.max(0, DROP_MIN_DISTANCE * DROP_MIN_DISTANCE - dx * dx));
  const above = up >= rise || up >= down;
  const dy = clamp(above ? up : down, 0, rise);
  const x0 = dx > 0 ? (side === 1 ? x + dx : x - dx - w) : x - w / 2;
  const leftPos = clamp(x0, pad, maxLeft);
  const topPos = clamp(above ? y - dy - h : y + dy, pad, maxTop);
  return {
    left: leftPos,
    top: topPos,
    width: w,
    height: h,
    side,
    above,
    transformOrigin: `${side === 1 ? 'left' : 'right'} ${above ? 'bottom' : 'top'}`,
  };
}

export function pointInDropTarget(
  layout: Pick<DropTargetLayout, 'left' | 'top' | 'width' | 'height'>,
  x: number,
  y: number,
): boolean {
  return (
    x >= layout.left &&
    x <= layout.left + layout.width &&
    y >= layout.top &&
    y <= layout.top + layout.height
  );
}


/** 接收区悬停高亮时的放大比例（与 styles.ts 的 .ff-dock.hot transform 共用）。 */
export const DROP_TARGET_HOT_SCALE = 1.035;

/** 蓝区视觉范围（按 transformOrigin 缩放后的真实可见矩形），命中判定必须与它一致。 */
export function hotDropTargetRect(
  layout: DropTargetLayout,
  scale: number = DROP_TARGET_HOT_SCALE,
): { left: number; top: number; width: number; height: number } {
  const [originX = 'left', originY = 'bottom'] = layout.transformOrigin.split(' ');
  const width = layout.width * scale;
  const height = layout.height * scale;
  const left = originX === 'left' ? layout.left : layout.left + layout.width - width;
  const top = originY === 'top' ? layout.top : layout.top + layout.height - height;
  return { left, top, width, height };
}
