// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import {
  INLINE_SVG_LIMITS,
  rasterizeInlineSvgs,
  renderedSvgSize,
} from '../src/lib/inlineSvg';
import {
  extractArticleFromLiveDocumentAsync,
  extractInlineImages,
  prepareLiveDocumentClone,
} from '../src/lib/article';

function docFrom(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==';

afterEach(() => {
  // 活文档相关用例共用 jsdom 全局 document，跑完恢复干净页面。
  document.body.innerHTML = '';
});

describe('rasterizeInlineSvgs', () => {
  it('把正文里的大 SVG 换成占位 <img>，并登记占位→PNG 映射', async () => {
    const clone = docFrom(
      '<body><p>前</p><svg width="800" height="600" aria-label="结构图"><rect/></svg><p>后</p></body>',
    );
    const stats = await rasterizeInlineSvgs(clone, null, async () => ({
      dataUrl: PNG,
      width: 800,
      height: 600,
    }));
    expect(stats.replaced).toBe(1);
    expect(stats.skipped).toBe(0);
    expect(clone.querySelectorAll('svg').length).toBe(0);
    const img = clone.querySelector('img');
    expect(img).not.toBeNull();
    const src = img?.getAttribute('src') ?? '';
    // 克隆里是占位 URL（data URL 会被 Defuddle 的 removeSmallImages 剔除）。
    expect(src.startsWith('https://inline-svg.fullfold.invalid/')).toBe(true);
    expect(stats.replacements.get(src)).toBe(PNG);
    expect(img?.getAttribute('width')).toBe('800');
    expect(img?.getAttribute('height')).toBe('600');
    expect(img?.getAttribute('alt')).toBe('结构图');
    // 前后正文节点不受影响。
    expect(clone.body.textContent).toContain('前');
    expect(clone.body.textContent).toContain('后');
  });

  it('≤32px 的图标跳过，只有 viewBox 的插图仍按 viewBox 尺寸处理', async () => {
    const clone = docFrom(
      '<body><svg width="16" height="16"></svg><svg></svg><svg viewBox="0 0 640 480"></svg></body>',
    );
    const stats = await rasterizeInlineSvgs(clone, null, async () => ({
      dataUrl: PNG,
      width: 640,
      height: 480,
    }));
    expect(stats.replaced).toBe(1);
    expect(stats.skipped).toBe(2);
    expect(clone.querySelectorAll('svg').length).toBe(2);
    expect(clone.querySelectorAll('img').length).toBe(1);
  });

  it('活元素布局尺寸优先于声明尺寸', () => {
    const svg = docFrom('<svg width="16" height="16"></svg>').querySelector('svg')!;
    const live = docFrom('<svg width="16" height="16"></svg>').querySelector('svg')!;
    live.getBoundingClientRect = () =>
      ({ width: 720, height: 480, top: 0, left: 0, right: 720, bottom: 480, x: 0, y: 0 }) as DOMRect;
    expect(renderedSvgSize(live, svg)).toEqual({ width: 720, height: 480 });
  });

  it('克隆删除隐藏 SVG 后，内容 SVG 仍按活文档序号配对尺寸', async () => {
    // 活文档里前面有一个 display:none 的图标；克隆阶段它会被删除。
    // 若按下标配对，内容 SVG 会错拿图标的布局尺寸。
    document.body.innerHTML =
      '<svg style="display:none" width="16" height="16"></svg><svg width="800" height="600"></svg>';
    const liveSvgCount = document.body.querySelectorAll('svg').length;
    expect(liveSvgCount).toBe(2);
    const clone = prepareLiveDocumentClone(document, window, 'https://example.com/post');
    expect(clone.body.querySelectorAll('svg').length).toBe(1);

    let pairedWidth: string | null = 'unset';
    const stats = await rasterizeInlineSvgs(clone, document, async (_svg, liveSvg) => {
      pairedWidth = liveSvg?.getAttribute('width') ?? null;
      return { dataUrl: PNG, width: 800, height: 600 };
    });
    expect(stats.replaced).toBe(1);
    expect(pairedWidth).toBe('800');
  });

  it('单页超过 20 个后只替换前 20 个', async () => {
    const svgs = Array.from(
      { length: 25 },
      () => '<svg width="400" height="300"></svg>',
    ).join('');
    const clone = docFrom(`<body>${svgs}</body>`);
    const stats = await rasterizeInlineSvgs(clone, null, async () => ({
      dataUrl: PNG,
      width: 400,
      height: 300,
    }));
    expect(stats.replaced).toBe(INLINE_SVG_LIMITS.maxCount);
    expect(stats.skipped).toBe(5);
    expect(stats.replacements.size).toBe(INLINE_SVG_LIMITS.maxCount);
  });

  it('data URL 超预算、渲染抛错或返回非 PNG 时跳过且不破坏文档', async () => {
    const clone = docFrom(
      '<body><svg width="400" height="300"></svg><svg width="400" height="300"></svg><svg width="400" height="300"></svg></body>',
    );
    let call = 0;
    const stats = await rasterizeInlineSvgs(clone, null, async () => {
      call += 1;
      if (call === 1) {
        return {
          dataUrl: 'data:image/png;base64,' + 'A'.repeat(INLINE_SVG_LIMITS.maxDataUrlChars + 1),
          width: 400,
          height: 300,
        };
      }
      if (call === 2) throw new Error('boom');
      return { dataUrl: 'data:image/webp;base64,AAAA', width: 400, height: 300 };
    });
    expect(stats.replaced).toBe(0);
    expect(stats.skipped).toBe(3);
    expect(stats.replacements.size).toBe(0);
    expect(clone.querySelectorAll('svg').length).toBe(3);
    expect(clone.querySelectorAll('img').length).toBe(0);
  });
});

describe('内联 SVG 与 Defuddle 全链路', () => {
  it('占位 URL 过 Defuddle 后回填为 PNG data URL，进入 Markdown 与图片清单', async () => {
    document.title = '图解页';
    document.body.innerHTML = [
      '<article><h1>图解</h1>',
      '<p>这是足够长的正文段落，用来通过 Defuddle 的正文识别。</p>',
      '<svg width="800" height="600"><rect width="800" height="600" fill="red"/></svg>',
      '<p>结尾段落同样保持完整。</p></article>',
    ].join('');
    const page = await extractArticleFromLiveDocumentAsync(document, window, {
      rasterizeSvg: async () => ({ dataUrl: PNG, width: 800, height: 600 }),
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    expect(page.article.markdown).toContain(PNG);
    expect(page.article.html).toContain(PNG);
    expect(page.article.inlineImages).toContain(PNG);
    expect(page.article.markdown).not.toContain('fullfold.invalid');
    expect(page.article.html).not.toContain('fullfold.invalid');
  });
});

describe('extractInlineImages 对内联栅格化结果的收集', () => {
  it('接收 PNG data URL，拒绝其它 data URL，正常地址不受影响', () => {
    const html = [
      `<img src="${PNG}">`,
      '<img src="data:image/gif;base64,R0lGOD">',
      '<img src="data:image/svg+xml;base64,PHN2Zz4=">',
      '<img src="https://example.com/a.png">',
    ].join('');
    expect(extractInlineImages(html, 'https://example.com/post')).toEqual([
      PNG,
      'https://example.com/a.png',
    ]);
  });

  it('单页 data 图数量上限与栅格化预算一致', () => {
    const imgs = Array.from(
      { length: INLINE_SVG_LIMITS.maxCount + 3 },
      (_, i) => `<img src="data:image/png;base64,${'A'.repeat(8)}${i}">`,
    ).join('');
    const urls = extractInlineImages(imgs, 'https://example.com/post');
    expect(urls.length).toBe(INLINE_SVG_LIMITS.maxCount);
  });
});
