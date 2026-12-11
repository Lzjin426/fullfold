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

  it('noscript 文本形态（浏览器脚本启用时的真实形态）里的回退图参与收集', async () => {
    // 浏览器启用脚本时 noscript 内容是文本节点：标签以实体形式存在，document.images 看不到它。
    document.body.innerHTML = `
      <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" alt="未加载的占位">
      <noscript>&lt;img src="https://cdn.example.com/noscript-real.jpg" alt="回退图"&gt;</noscript>
    `;
    expect(document.images).toHaveLength(1);
    const result = await collectPageImages({ scroll: false });
    expect(result.images.map((img) => img.url)).toContain(
      'https://cdn.example.com/noscript-real.jpg',
    );
  });

  it('noscript 已解析成真实节点的环境同样收得到，且不会与正文图重复', async () => {
    document.body.innerHTML = `
      <article>
        <img src="https://cdn.example.com/dup-open.jpg">
        <noscript><img src="https://cdn.example.com/dup-open.jpg"></noscript>
      </article>`;
    const result = await collectPageImages({ scroll: false });
    const matches = result.images.filter(
      (img) => img.url === 'https://cdn.example.com/dup-open.jpg',
    );
    expect(matches).toHaveLength(1);
  });

  it('扩展 data-* 候选：data-echo / data-lazyload / data-original-src 也能取到真实地址', async () => {
    document.body.innerHTML = `
      <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" data-echo="/echo.jpg">
      <img src="data:image/svg+xml;base64,AAA=" data-lazyload="/lazyload.jpg">
      <img data-original-src="/original-src.jpg">`;
    const result = await collectPageImages({ scroll: false });
    const urls = result.images.map((img) => img.url);
    expect(urls).toContain(resolveUrl('/echo.jpg'));
    expect(urls).toContain(resolveUrl('/lazyload.jpg'));
    expect(urls).toContain(resolveUrl('/original-src.jpg'));
  });

  it('noscript 回退里的统计像素（Meta Pixel 1×1 / 统计域名）不会进收图结果', async () => {
    document.body.innerHTML = `
      <img src="https://cdn.example.com/real.jpg" alt="正文图">
      <noscript><img height="1" width="1" src="https://www.facebook.com/tr?id=123&amp;ev=PageView"></noscript>
      <noscript><img src="https://www.googletagmanager.com/collect?x=1"></noscript>`;
    const result = await collectPageImages({ scroll: false });
    expect(result.images.map((img) => img.url)).toEqual([
      'https://cdn.example.com/real.jpg',
    ]);
  });

  it('noscript 里只有回退地址的正常图不被像素文件名误杀，beacon/spacer 仍拦截', async () => {
    document.body.innerHTML = `
      <noscript><img src="https://cdn.example.com/pixels-camera.jpg" alt="相机样片"></noscript>
      <noscript><img src="https://cdn.example.com/tracking-shots.jpg" alt="追拍照片"></noscript>
      <noscript><img src="https://cdn.example.com/beacon.gif"></noscript>
      <noscript><img src="https://cdn.example.com/spacer-transparent.png"></noscript>`;
    const result = await collectPageImages({ scroll: false });
    expect(result.images.map((img) => img.url)).toEqual([
      'https://cdn.example.com/pixels-camera.jpg',
      'https://cdn.example.com/tracking-shots.jpg',
    ]);
  });

  it('普通页面图不受统计像素文件名规则误杀（pixels-camera / tracking-shots）', async () => {
    document.body.innerHTML = `
      <img src="https://cdn.example.com/pixels-camera.jpg" alt="相机样片">
      <img src="https://cdn.example.com/tracking-shots.jpg" alt="追拍照片">
      <img src="https://cdn.example.com/transparent-bg.png" alt="透明底素材">`;
    const result = await collectPageImages({ scroll: false });
    expect(result.images.map((img) => img.url)).toEqual([
      'https://cdn.example.com/pixels-camera.jpg',
      'https://cdn.example.com/tracking-shots.jpg',
      'https://cdn.example.com/transparent-bg.png',
    ]);
  });

  it('已有 srcset 优先级不回退：srcset 最大候选仍压过 data-* 候选', async () => {
    document.body.innerHTML = `
      <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw="
        srcset="/best-1200.jpg 1200w" data-echo="/echo-lower.jpg">`;
    const result = await collectPageImages({ scroll: false });
    expect(result.images[0]!.url).toBe(resolveUrl('/best-1200.jpg'));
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
