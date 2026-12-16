import { describe, expect, it } from 'vitest';
import {
  computeCropRect,
  readViewportSnapshot,
  viewportSnapshotsEqual,
} from '../src/lib/screenshotGeometry';

function source(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    innerWidth: 1024,
    innerHeight: 768,
    scrollX: 0,
    scrollY: 0,
    devicePixelRatio: 2,
    visualViewport: {
      scale: 1,
      width: 1024,
      height: 768,
      offsetLeft: 0,
      offsetTop: 0,
    },
    ...overrides,
  };
}

describe('截图视口快照与坐标系', () => {
  it('相同视口快照相等；滚动、缩放、DPR、窗口尺寸、双指缩放或视觉视口偏移都会判定为变化', () => {
    const base = readViewportSnapshot(source() as never);
    expect(viewportSnapshotsEqual(base, readViewportSnapshot(source() as never))).toBe(true);
    expect(
      viewportSnapshotsEqual(base, readViewportSnapshot(source({ scrollY: 1 }) as never)),
    ).toBe(false);
    expect(
      viewportSnapshotsEqual(base, readViewportSnapshot(source({ innerWidth: 1023 }) as never)),
    ).toBe(false);
    expect(
      viewportSnapshotsEqual(base, readViewportSnapshot(source({ innerHeight: 767 }) as never)),
    ).toBe(false);
    expect(
      viewportSnapshotsEqual(base, readViewportSnapshot(source({ devicePixelRatio: 1.5 }) as never)),
    ).toBe(false);
    expect(
      viewportSnapshotsEqual(
        base,
        readViewportSnapshot(
          source({
            visualViewport: { scale: 1.25, width: 819, height: 614, offsetLeft: 10, offsetTop: 0 },
          }) as never,
        ),
      ),
    ).toBe(false);
  });

  it('裁切使用截图时刻的视口尺寸，解码期间视口改变也不会错位', () => {
    const captureSpace = readViewportSnapshot(source() as never);
    // 截图位图为 2x（2048×1536）；选区 CSS (220,160) 500×320。
    const crop = computeCropRect({
      rect: { x: 220, y: 160, width: 500, height: 320 },
      viewportCssWidth: captureSpace.viewportWidth,
      viewportCssHeight: captureSpace.viewportHeight,
      imageWidth: 2048,
      imageHeight: 1536,
    });
    expect(crop).toEqual({ x: 440, y: 320, width: 1000, height: 640 });
    // 若误用解码后缩小的视口宽度（比如 500），会得到完全不同的错位裁切。
    const wrong = computeCropRect({
      rect: { x: 220, y: 160, width: 500, height: 320 },
      viewportCssWidth: 500,
      viewportCssHeight: 375,
      imageWidth: 2048,
      imageHeight: 1536,
    });
    expect(wrong).not.toEqual(crop);
  });
});

describe('捏合缩放视觉视口裁切（回归）', () => {
  it('2x 缩放与非零偏移按真实可视区域映射，选区在可视区内完整放大', () => {
    const captureSpace = readViewportSnapshot(
      source({
        visualViewport: {
          scale: 2,
          width: 512,
          height: 384,
          offsetLeft: 100,
          offsetTop: 50,
        },
      }) as never,
    );
    const crop = computeCropRect({
      rect: { x: 120, y: 110, width: 300, height: 200 },
      viewportCssWidth: captureSpace.viewportWidth,
      viewportCssHeight: captureSpace.viewportHeight,
      imageWidth: 2048,
      imageHeight: 1536,
      visualViewport: {
        scale: captureSpace.visualViewportScale,
        width: captureSpace.visualViewportWidth,
        height: captureSpace.visualViewportHeight,
        offsetLeft: captureSpace.visualViewportOffsetLeft,
        offsetTop: captureSpace.visualViewportOffsetTop,
      },
    });
    // 相对可视区域左上角：(120-100, 110-50) * (2048/512) = (80, 240)；宽高 * 4。
    expect(crop).toEqual({ x: 80, y: 240, width: 1200, height: 800 });
  });

  it('复核样例：选区越过可视区域边界时按可视区域映射并裁到图像范围', () => {
    const crop = computeCropRect({
      rect: { x: 220, y: 160, width: 500, height: 320 },
      viewportCssWidth: 1024,
      viewportCssHeight: 768,
      imageWidth: 2048,
      imageHeight: 1536,
      visualViewport: { scale: 2, width: 512, height: 384, offsetLeft: 100, offsetTop: 50 },
    });
    expect(crop).toEqual({ x: 480, y: 440, width: 1568, height: 1096 });
    expect(crop).not.toEqual({ x: 440, y: 320, width: 1000, height: 640 });
  });

  it('普通 1x 视口保持原映射；不完整或自相矛盾的缩放信息拒绝裁切', () => {
    const normal = computeCropRect({
      rect: { x: 220, y: 160, width: 500, height: 320 },
      viewportCssWidth: 1024,
      viewportCssHeight: 768,
      imageWidth: 2048,
      imageHeight: 1536,
      visualViewport: { scale: 1, width: 1024, height: 768, offsetLeft: 0, offsetTop: 0 },
    });
    expect(normal).toEqual({ x: 440, y: 320, width: 1000, height: 640 });

    // 缩放倍率与可视宽高对不上：不能猜，必须拒绝。
    expect(() =>
      computeCropRect({
        rect: { x: 220, y: 160, width: 500, height: 320 },
        viewportCssWidth: 1024,
        viewportCssHeight: 768,
        imageWidth: 2048,
        imageHeight: 1536,
        visualViewport: { scale: 2, width: 1024, height: 768, offsetLeft: 0, offsetTop: 0 },
      }),
    ).toThrow();

    // 偏移把可视区域推到布局视口外，同样拒绝而不是裁错。
    expect(() =>
      computeCropRect({
        rect: { x: 220, y: 160, width: 500, height: 320 },
        viewportCssWidth: 1024,
        viewportCssHeight: 768,
        imageWidth: 2048,
        imageHeight: 1536,
        visualViewport: { scale: 2, width: 512, height: 384, offsetLeft: 900, offsetTop: 50 },
      }),
    ).toThrow();

    // 视口快照缺少真实可视高度（缩放态下默认成布局高度）时不能当作有效裁切。
    const brokenSpace = readViewportSnapshot(
      source({
        visualViewport: { scale: 2, width: 512, offsetLeft: 100, offsetTop: 50 },
      }) as never,
    );
    expect(() =>
      computeCropRect({
        rect: { x: 120, y: 110, width: 300, height: 200 },
        viewportCssWidth: brokenSpace.viewportWidth,
        viewportCssHeight: brokenSpace.viewportHeight,
        imageWidth: 2048,
        imageHeight: 1536,
        visualViewport: {
          scale: brokenSpace.visualViewportScale,
          width: brokenSpace.visualViewportWidth,
          height: brokenSpace.visualViewportHeight,
          offsetLeft: brokenSpace.visualViewportOffsetLeft,
          offsetTop: brokenSpace.visualViewportOffsetTop,
        },
      }),
    ).toThrow();
  });
});
