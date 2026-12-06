// @vitest-environment jsdom
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { collectPageImages } from '../src/lib/collect';

const resolveUrl = (path: string): string => new URL(path, document.baseURI).href;
const originalScrollTo = window.scrollTo;

beforeAll(() => {
  // jsdom 不做布局，按 data-test-width/height 伪造元素尺寸
  (window.Element.prototype as unknown as { getBoundingClientRect: () => DOMRect }).getBoundingClientRect =
    function (this: HTMLElement) {
      const width = Number(this.dataset?.testWidth ?? 0);
      const height = Number(this.dataset?.testHeight ?? 0);
      return {
        width,
        height,
        top: 0,
        left: 0,
        right: width,
        bottom: height,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      } as DOMRect;
    };
});

beforeEach(() => {
  document.body.innerHTML = '';
});

afterAll(() => {
  window.scrollTo = originalScrollTo;
});

describe('collectPageImages', () => {
  it('为每个 img 选择 srcset 中最大的候选', async () => {
    document.body.innerHTML = `
      <img src="/small.jpg" srcset="/w300.jpg 300w, /w1200.jpg 1200w, /w800.jpg 800w" alt="示例图">
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/w1200.jpg'));
    expect(result.images[0]!.alt).toBe('示例图');
  });

  it('data-src 优先于 data: 占位符', async () => {
    document.body.innerHTML = `
      <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" data-src="/lazy.jpg" alt="懒加载">
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/lazy.jpg'));
  });

  it('picture/source 的 srcset 也参与最大候选选择', async () => {
    document.body.innerHTML = `
      <picture>
        <source srcset="/p2000.jpg 2000w">
        <img src="/p800.jpg" alt="">
      </picture>
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/p2000.jpg'));
  });

  it('figure/figcaption 文本作为 caption 并压缩空白', async () => {
    document.body.innerHTML = `
      <figure>
        <img src="/fig.jpg" alt="图">
        <figcaption>  一段
          图注  文字 </figcaption>
      </figure>
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.caption).toBe('一段 图注 文字');
  });

  it('收集 background-image 并带上元素尺寸', async () => {
    document.body.innerHTML = `
      <div data-test-width="800" data-test-height="600" style="background-image: url('/bg.jpg')"></div>
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/bg.jpg'));
    expect(result.images[0]!.width).toBe(800);
    expect(result.images[0]!.height).toBe(600);
  });

  it('按 URL 去重并忽略 data:/blob:', async () => {
    document.body.innerHTML = `
      <img src="/dup.jpg">
      <img src="/dup.jpg" alt="第二次出现的同一张图">
      <img src="data:image/png;base64,AAA=">
      <img src="blob:https://example.com/123">
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/dup.jpg'));
    expect(result.images[0]!.alt).toBe('第二次出现的同一张图');
  });
});

describe('collectPageImages 滚动策略', () => {
  it('默认不滚动页面（打开弹窗 / 切换标签页不再让网页上下乱窜）', async () => {
    document.body.innerHTML = '<img src="/default.jpg" alt="默认">';
    const scrollTo = vi.fn();
    window.scrollTo = scrollTo as unknown as typeof window.scrollTo;

    const result = await collectPageImages();

    expect(scrollTo).not.toHaveBeenCalled();
    expect(result.images).toHaveLength(1);
    expect(result.images[0]!.url).toBe(resolveUrl('/default.jpg'));
  });

  it('只有显式传 scroll: true 才滚动，并在结束后回到原位置', async () => {
    document.body.innerHTML = '<img src="/scrolled.jpg" alt="懒加载">';
    let y = 0;
    const positions: number[] = [];
    Object.defineProperty(window, 'scrollY', { configurable: true, get: () => y });
    Object.defineProperty(window, 'innerHeight', { configurable: true, value: 800 });
    Object.defineProperty(document.documentElement, 'scrollHeight', {
      configurable: true,
      get: () => 4000,
    });
    window.scrollTo = ((_x: number, next: number) => {
      y = next;
      positions.push(next);
    }) as unknown as typeof window.scrollTo;

    const result = await collectPageImages({ scroll: true });

    expect(positions.length).toBeGreaterThan(1);
    expect(Math.max(...positions)).toBeGreaterThan(0);
    expect(y).toBe(0);
    expect(result.images).toHaveLength(1);
  });
});
