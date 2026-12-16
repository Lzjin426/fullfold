import { describe, expect, it } from 'vitest';
import {
  DROP_MIN_DISTANCE,
  DROP_OFFSET_X,
  DROP_TARGET_HEIGHT,
  DROP_TARGET_PAD,
  DROP_TARGET_WIDTH,
  DROP_TARGET_HOT_SCALE,
  hotDropTargetRect,
  layoutDropTarget,
  pointInDropTarget,
} from '../src/lib/dragState';

describe('拖拽接收区定位（第 3 版）', () => {
  it('默认放在起拖点右上方：左下角右 112 / 上 66，最近边缘距离 130px', () => {
    const l = layoutDropTarget(200, 300, 1024, 768);
    expect(l).toMatchObject({
      width: DROP_TARGET_WIDTH,
      height: DROP_TARGET_HEIGHT,
      left: 200 + DROP_OFFSET_X,
      top: 300 - 66 - DROP_TARGET_HEIGHT,
      side: 1,
      above: true,
      transformOrigin: 'left bottom',
    });
    const nearestX = l.left;
    const nearestY = l.top + l.height;
    expect(Math.hypot(nearestX - 200, nearestY - 300)).toBeCloseTo(DROP_MIN_DISTANCE, 5);
  });

  it('右侧空间不足时翻到左边，上方不足时翻到下方，并换算缩放原点', () => {
    const rightEdge = layoutDropTarget(900, 300, 1024, 768);
    expect(rightEdge.side).toBe(-1);
    expect(rightEdge.above).toBe(true);
    expect(rightEdge.transformOrigin).toBe('right bottom');
    expect(rightEdge.left).toBe(900 - DROP_OFFSET_X - DROP_TARGET_WIDTH);
    expect(Math.hypot(900 - (rightEdge.left + rightEdge.width), 300 - (rightEdge.top + rightEdge.height))).toBeCloseTo(130, 5);

    const topEdge = layoutDropTarget(400, 80, 1024, 768);
    expect(topEdge.side).toBe(1);
    expect(topEdge.above).toBe(false);
    expect(topEdge.transformOrigin).toBe('left top');
    expect(topEdge.top).toBe(80 + 66);
  });

  it('窄窗不溢出：按 14px 留边并收窄宽度', () => {
    const narrow = layoutDropTarget(160, 120, 320, 480);
    expect(narrow.width).toBe(152);
    expect(narrow.left).toBeGreaterThanOrEqual(DROP_TARGET_PAD);
    expect(narrow.left + narrow.width).toBeLessThanOrEqual(320 - DROP_TARGET_PAD);
    expect(narrow.top).toBeGreaterThanOrEqual(DROP_TARGET_PAD);
    expect(narrow.top + narrow.height).toBeLessThanOrEqual(480 - DROP_TARGET_PAD);

    const tiny = layoutDropTarget(100, 100, 170, 140);
    expect(tiny.width).toBe(170 - DROP_TARGET_PAD * 2);
    expect(tiny.height).toBe(DROP_TARGET_HEIGHT);
    expect(tiny.left).toBe(DROP_TARGET_PAD);
    expect(tiny.top).toBe(DROP_TARGET_PAD);
  });

  it('区内松手判定包含边界，区外不命中', () => {
    const l = layoutDropTarget(200, 300, 1024, 768);
    expect(pointInDropTarget(l, l.left, l.top)).toBe(true);
    expect(pointInDropTarget(l, l.left + l.width, l.top + l.height)).toBe(true);
    expect(pointInDropTarget(l, l.left - 1, l.top + 10)).toBe(false);
    expect(pointInDropTarget(l, l.left + 10, l.top + l.height + 1)).toBe(false);
    expect(pointInDropTarget(l, 200, 300)).toBe(false);
  });

  it('蓝区放大命中范围按 transformOrigin 对齐，可见蓝区边缘也能命中', () => {
    expect(DROP_TARGET_HOT_SCALE).toBe(1.035);
    const l = layoutDropTarget(200, 300, 1024, 768);
    const hot = hotDropTargetRect(l);
    // origin = left bottom：左/下边不动，向右上放大。
    expect(hot.left).toBeCloseTo(l.left, 5);
    expect(hot.top + hot.height).toBeCloseTo(l.top + l.height, 5);
    expect(hot.width).toBeCloseTo(l.width * DROP_TARGET_HOT_SCALE, 5);
    expect(hot.height).toBeCloseTo(l.height * DROP_TARGET_HOT_SCALE, 5);
    const edgeX = l.left + l.width + 2;
    const edgeY = l.top + l.height / 2;
    expect(pointInDropTarget(l, edgeX, edgeY)).toBe(false);
    expect(pointInDropTarget(hot, edgeX, edgeY)).toBe(true);

    const rightSide = layoutDropTarget(900, 300, 1024, 768);
    expect(rightSide.transformOrigin).toBe('right bottom');
    const rightHot = hotDropTargetRect(rightSide);
    expect(rightHot.left + rightHot.width).toBeCloseTo(
      rightSide.left + rightSide.width,
      5,
    );
    expect(rightHot.left).toBeLessThan(rightSide.left);
    expect(rightHot.top).toBeLessThan(rightSide.top);
  });
});
