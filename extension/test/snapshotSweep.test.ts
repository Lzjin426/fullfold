// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import {
  needsSnapshotSweep,
  SWEEP_OVERLAY_ATTR,
  warmPageForSnapshot,
} from '../src/lib/snapshotSweep';

function fakeWindow(initialY: number, viewport = 400) {
  let y = initialY;
  let scrollCalls = 0;
  const win = {
    innerHeight: viewport,
    get scrollY() {
      return y;
    },
    get scrollX() {
      return 0;
    },
    getComputedStyle: window.getComputedStyle.bind(window),
    scrollTo(next: { top: number }) {
      scrollCalls += 1;
      y = next.top;
    },
    get scrollCalls() {
      return scrollCalls;
    },
    setY(value: number) {
      y = value;
    },
  };
  return win;
}

function pageHeight(value: number): () => void {
  const previous = Object.getOwnPropertyDescriptor(document.documentElement, 'scrollHeight');
  Object.defineProperty(document.documentElement, 'scrollHeight', {
    configurable: true,
    get: () => value,
  });
  return () => {
    if (previous) Object.defineProperty(document.documentElement, 'scrollHeight', previous);
    else delete (document.documentElement as unknown as { scrollHeight?: number }).scrollHeight;
  };
}

afterEach(() => {
  document.body.innerHTML = '';
});

describe('快照扫页', () => {
  it('短页与已到底直接跳过，不截图不滚动', async () => {
    document.body.innerHTML = '<p>短页</p>';
    const restore = pageHeight(300);
    try {
      const win = fakeWindow(0);
      expect(needsSnapshotSweep(document, win as unknown as Window)).toBe(false);
      let captured = 0;
      const result = await warmPageForSnapshot(document, win as unknown as Window, {}, {
        captureVisible: async () => {
          captured += 1;
          return 'data:image/png;base64,AAAA';
        },
        sleep: async () => undefined,
      });
      expect(result.swept).toBe(false);
      expect(captured).toBe(0);
      expect(win.scrollCalls).toBe(0);
    } finally {
      restore();
    }
  });

  it('长页定格遮罩、扫到底后恢复原始滚动位置并撤罩', async () => {
    document.body.innerHTML = '<div style="height:1200px">内容</div>';
    let height = 1400;
    const previous = Object.getOwnPropertyDescriptor(document.documentElement, 'scrollHeight');
    Object.defineProperty(document.documentElement, 'scrollHeight', {
      configurable: true,
      get: () => height,
    });
    try {
      const win = fakeWindow(120);
      let captured = 0;
      const result = await warmPageForSnapshot(document, win as unknown as Window, {}, {
        captureVisible: async () => {
          captured += 1;
          return 'data:image/png;base64,AAAA';
        },
        sleep: async () => undefined,
      });
      expect(result.swept).toBe(true);
      expect(result.captured).toBe(true);
      expect(result.overlay).toBe(true);
      expect(result.steps).toBeGreaterThan(0);
      expect(captured).toBe(1);
      expect(win.scrollY).toBe(120);
      expect(document.querySelector(`[${SWEEP_OVERLAY_ATTR}]`)).toBeNull();
      height = 1400;
    } finally {
      if (previous) Object.defineProperty(document.documentElement, 'scrollHeight', previous);
      else delete (document.documentElement as unknown as { scrollHeight?: number }).scrollHeight;
    }
  });

  it('截图不可用时用 DOM 克隆遮罩降级，仍会扫页', async () => {
    document.body.innerHTML = '<div style="height:1200px">内容</div>';
    const restore = pageHeight(1400);
    try {
      const win = fakeWindow(0);
      const result = await warmPageForSnapshot(document, win as unknown as Window, {}, {
        captureVisible: async () => null,
        sleep: async () => undefined,
      });
      expect(result.captured).toBe(false);
      expect(result.overlay).toBe(true);
      expect(result.swept).toBe(true);
      expect(document.querySelector(`[${SWEEP_OVERLAY_ATTR}]`)).toBeNull();
    } finally {
      restore();
    }
  });

  it('无限增长页面受步数上限刹停，finally 仍恢复位置', async () => {
    document.body.innerHTML = '<div style="height:1200px">内容</div>';
    let height = 1200;
    let restoreHeight = pageHeight(height);
    const win = fakeWindow(0);
    win.scrollTo = (next: { top: number }) => {
      height += 300;
      Object.defineProperty(document.documentElement, 'scrollHeight', {
        configurable: true,
        get: () => height,
      });
      win.setY(next.top);
    };
    try {
      const result = await warmPageForSnapshot(document, win as unknown as Window, {
        maxSteps: 3,
        maxHeightPx: 100_000,
        settleMs: 0,
      }, {
        captureVisible: async () => null,
        sleep: async () => undefined,
      });
      expect(result.steps).toBe(3);
      expect(result.stoppedBy).toBe('steps');
      expect(document.querySelector(`[${SWEEP_OVERLAY_ATTR}]`)).toBeNull();
    } finally {
      restoreHeight();
    }
  });

  it('扫页中途抛错也在 finally 撤罩并恢复滚动', async () => {
    document.body.innerHTML = '<div style="height:1200px">内容</div>';
    const restore = pageHeight(1400);
    try {
      const win = fakeWindow(80);
      let sleeps = 0;
      const result = await warmPageForSnapshot(document, win as unknown as Window, {}, {
        captureVisible: async () => 'data:image/png;base64,AAAA',
        sleep: async () => {
          sleeps += 1;
          if (sleeps === 1) throw new Error('boom');
        },
      });
      expect(result.stoppedBy).toBe('error');
      expect(win.scrollY).toBe(80);
      expect(document.querySelector(`[${SWEEP_OVERLAY_ATTR}]`)).toBeNull();
    } finally {
      restore();
    }
  });
});
