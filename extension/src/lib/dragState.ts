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
