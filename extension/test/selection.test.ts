// @vitest-environment jsdom
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  extractArticleFromLiveDocumentAsync,
  extractSelectionFromLiveDocument,
  VIDEO_PLACEHOLDER_TEXT,
  NO_SELECTION_ERROR,
  parseSrcset,
} from '../src/lib/article';
import { collectPageImages } from '../src/lib/collect';
import { detectPageSelection, hasUsableSelectionText, shouldShowXPanel } from '../src/lib/selection';

const BASE = 'https://example.com/posts/';

function setupPage(bodyHtml: string): void {
  document.head.innerHTML = `
    <title>选区测试文章 - 示例站</title>
    <base href="${BASE}">
    <meta name="author" content="李四">
    <meta property="article:published_time" content="2026-11-30T08:00:00Z">
  `;
  document.body.innerHTML = bodyHtml;
}

/** 选中从 startNode 开始到 endNode 结束（均为整节点）的内容 */
function selectNodes(startNode: Node, endNode: Node = startNode): Range {
  const range = document.createRange();
  range.setStartBefore(startNode);
  range.setEndAfter(endNode);
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
  return range;
}

/** jsdom 遵循规范只支持单个 Range，这里伪造一个多 Range 的 Selection 用于验证拼接 */
function fakeWindowWithRanges(ranges: Range[]): Window {
  const fakeSelection = {
    rangeCount: ranges.length,
    isCollapsed: false,
    getRangeAt: (index: number) => ranges[index],
    toString: () => ranges.map((r) => r.toString()).join(''),
  } as unknown as Selection;
  return {
    location: window.location,
    getSelection: () => fakeSelection,
  } as unknown as Window;
}

beforeAll(() => {
  // jsdom 不做布局，按 data-test-width/height 伪造元素尺寸
  (window.Element.prototype as unknown as { getBoundingClientRect: () => DOMRect }).getBoundingClientRect =
    function (this: HTMLElement) {
      const width = Number(this.dataset?.testWidth ?? 0);
      const height = Number(this.dataset?.testHeight ?? 0);
      return { width, height, top: 0, left: 0, right: width, bottom: height, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
    };
});

beforeEach(() => {
  window.getSelection()?.removeAllRanges();
  (document.activeElement as HTMLElement | null)?.blur?.();
  document.body.innerHTML = '';
});

describe('extractSelectionFromLiveDocument', () => {
  it('选中段落 + 链接 + 图片 → Markdown 与 inlineImages 正确，地址为绝对 URL', () => {
    setupPage(`
      <article>
        <p id="before">选区之前的段落，不应出现。</p>
        <p id="p1">第一段带 <strong>粗体</strong> 与 <a href="../related">相对链接</a>。</p>
        <p id="p2"><img src="img/a.jpg" alt="示意图"></p>
        <p id="p3">第三段结尾。</p>
        <p id="after">选区之后的段落，不应出现。</p>
      </article>
    `);
    selectNodes(document.getElementById('p1')!, document.getElementById('p3')!);

    const res = extractSelectionFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const article = res.article;

    expect(article.markdown).toContain('**粗体**');
    expect(article.markdown).toContain('[相对链接](https://example.com/related)');
    expect(article.markdown).toContain('![示意图](https://example.com/posts/img/a.jpg)');
    expect(article.markdown).toContain('第三段结尾');
    expect(article.markdown).not.toContain('选区之前');
    expect(article.markdown).not.toContain('选区之后');
    expect(article.html).toContain('href="https://example.com/related"');
    expect(article.inlineImages).toEqual(['https://example.com/posts/img/a.jpg']);
    expect(article.cover).toBe('https://example.com/posts/img/a.jpg');
    expect(article.text).toContain('第一段带');
    expect(article.text).not.toContain('选区之后');
    expect(article.wordCount).toBeGreaterThan(0);
    // 元数据仍取自整页
    expect(article.title).toContain('选区测试文章');
    expect(article.author).toBe('李四');
    expect(article.published_at).toContain('2026-11-30');
  });

  it('开启视频占位时选区内的 video 变成独立占位并记录原地址', () => {
    setupPage(`
      <article>
        <p id="p1">视频前文字</p>
        <video id="v1" src="video/a.mp4" poster="cover.jpg"></video>
        <p id="p2">视频后文字</p>
      </article>
    `);
    selectNodes(document.getElementById('p1')!, document.getElementById('p2')!);
    const res = extractSelectionFromLiveDocument(document, window, {
      videoPlaceholders: true,
      videoMarkerNonce: 'testnonce',
    });
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.article.videoSlots?.[0]?.src).toBe('https://example.com/posts/video/a.mp4');
    expect(res.article.markdown).toContain(`[${VIDEO_PLACEHOLDER_TEXT}](${window.location.href})`);
    expect(res.article.html).toContain(window.location.href);
    expect(res.article.markdown).not.toContain('FULLFOLDVIDEO');
  });

  it('无图片时 cover 为 null', () => {
    setupPage('<p id="only">只有文字的选区内容。</p>');
    selectNodes(document.getElementById('only')!);
    const res = extractSelectionFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.article.cover).toBeNull();
    expect(res.article.inlineImages).toEqual([]);
  });

  it('还原懒加载 data-src 占位图', () => {
    setupPage(`
      <p id="lazy">懒加载图片前的文字
        <img src="data:image/svg+xml;base64,PHN2Zz4=" data-src="https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png" alt="懒图">
        <img data-actualsrc="lazy/b.jpg" alt="知乎图">
      </p>
    `);
    selectNodes(document.getElementById('lazy')!);
    const res = extractSelectionFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.article.inlineImages).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png',
      'https://example.com/posts/lazy/b.jpg',
    ]);
    expect(res.article.html).not.toContain('data:image/svg');
    expect(res.article.markdown).toContain('https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=png');
  });

  it('相对 srcset 取最大候选补全为绝对地址，Markdown 与 inlineImages 一致', () => {
    setupPage(`
      <p id="ss">带 srcset 的图片
        <img src="https://e.com/a.jpg" srcset="/_next/image?w=640 640w, /_next/image?w=1200 1200w" alt="响应式">
        <img data-src="lazy.jpg" data-srcset="lazy-1x.jpg 1x, lazy-2x.jpg 2x" alt="懒响应式">
        <picture><source srcset="/pic-2000.jpg 2000w"><img src="/pic-800.jpg" alt="picture"></picture>
      </p>
    `);
    selectNodes(document.getElementById('ss')!);
    const res = extractSelectionFromLiveDocument(document, window);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const expected = [
      'https://example.com/_next/image?w=1200',
      'https://example.com/posts/lazy-2x.jpg',
      'https://example.com/pic-800.jpg',
    ];
    expect(res.article.inlineImages).toEqual(expected);
    for (const url of expected) {
      expect(res.article.markdown).toContain(`(${url})`);
    }
    expect(res.article.markdown).not.toMatch(/\]\(\/_next/);
    expect(res.article.html).not.toMatch(/srcset=/);
    expect(res.article.html).not.toContain('<source');
  });

  describe('srcset 解析边界', () => {
    // Substack / Cloudinary 风格：URL 路径本身含逗号
    const small = 'https://substackcdn.com/image/fetch/w_424,c_limit,f_webp,q_auto:good/https%3A%2F%2Fa.png';
    const large = 'https://substackcdn.com/image/fetch/w_848,c_limit,f_webp,q_auto:good/https%3A%2F%2Fa.png';
    /** 选中只含一张图的段落，返回提取出的图片地址 */
    const imagesFromSelectedImg = (imgHtml: string): string[] => {
      setupPage(`<p id="one">配图 ${imgHtml}</p>`);
      selectNodes(document.getElementById('one')!);
      const res = extractSelectionFromLiveDocument(document, window);
      expect(res.ok).toBe(true);
      if (!res.ok) return [];
      // 不变量：图片地址均为绝对 http(s) 地址、不含空白与 %20，且出现在 Markdown 中
      for (const url of res.article.inlineImages) {
        expect(url).toMatch(/^https?:\/\//);
        expect(url).not.toMatch(/\s/);
        expect(url).not.toContain('%20');
        expect(res.article.markdown).toContain(`(${url})`);
      }
      return res.article.inlineImages;
    };

    it('逗号后无空格的紧凑 x 描述符写法', () => {
      expect(parseSrcset('a.jpg 1x,b.jpg 2x')).toEqual([
        { url: 'a.jpg', descriptor: '1x' },
        { url: 'b.jpg', descriptor: '2x' },
      ]);
      setupPage('<p id="one">配图 <img src="/orig.jpg" srcset="a.jpg 1x,b.jpg 2x"></p>');
      selectNodes(document.getElementById('one')!);
      const res = extractSelectionFromLiveDocument(document, window);
      expect(res.ok).toBe(true);
      if (!res.ok) return;
      expect(res.article.inlineImages).toEqual(['https://example.com/posts/b.jpg']);
      expect(res.article.markdown).not.toContain('%20');
      expect(res.article.html).not.toContain('%20');
    });

    it('逗号后无空格的紧凑 w 描述符写法', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="a.jpg 400w,b.jpg 800w,c.jpg 1200w">')).toEqual([
        'https://example.com/posts/c.jpg',
      ]);
    });

    it('URL 路径含逗号（Substack / Cloudinary 风格）时选中最大宽度的完整 URL', () => {
      expect(parseSrcset(`${small} 424w, ${large} 848w`)).toEqual([
        { url: small, descriptor: '424w' },
        { url: large, descriptor: '848w' },
      ]);
      expect(imagesFromSelectedImg(`<img src="/fallback.jpg" srcset="${small} 424w, ${large} 848w">`)).toEqual([
        large,
      ]);
    });

    it('纯空白或只有逗号的 srcset 不覆盖原 src', () => {
      expect(parseSrcset('   ')).toEqual([]);
      expect(parseSrcset(' , ')).toEqual([]);
      expect(imagesFromSelectedImg('<img src="keep-a.jpg" srcset="   ">')).toEqual([
        'https://example.com/posts/keep-a.jpg',
      ]);
      expect(imagesFromSelectedImg('<img src="keep-b.jpg" srcset=" , ">')).toEqual([
        'https://example.com/posts/keep-b.jpg',
      ]);
    });

    it('无描述符的单候选与逗号分隔的无描述符写法', () => {
      expect(parseSrcset('only.jpg')).toEqual([{ url: 'only.jpg', descriptor: '' }]);
      expect(parseSrcset('a.jpg, b.jpg 2x')).toEqual([
        { url: 'a.jpg', descriptor: '' },
        { url: 'b.jpg', descriptor: '2x' },
      ]);
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="only.jpg">')).toEqual([
        'https://example.com/posts/only.jpg',
      ]);
    });

    it('1.5x 与 2x 混用时选 2x', () => {
      expect(imagesFromSelectedImg('<img src="/1x.jpg" srcset="/2x.jpg 2x, /1_5x.jpg 1.5x">')).toEqual([
        'https://example.com/2x.jpg',
      ]);
    });

    it('含逗号路径的 URL 在 w 描述符后逗号无空格时仍选中最大宽度的完整 URL', () => {
      expect(imagesFromSelectedImg(`<img src="/fallback.jpg" srcset="${small} 424w,${large} 848w">`)).toEqual([
        large,
      ]);
    });

    it('忽略高度描述符 h', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="a.jpg 400w 300h, b.jpg 800w 600h">')).toEqual([
        'https://example.com/posts/b.jpg',
      ]);
    });

    it('换行与制表符作为空白分隔', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="\n a.jpg 400w,\n\tb.jpg 800w\n">')).toEqual([
        'https://example.com/posts/b.jpg',
      ]);
    });

    it('全部描述符非法时保留原 src', () => {
      expect(imagesFromSelectedImg('<img src="keep.jpg" srcset="a.jpg foo, b.jpg bar">')).toEqual([
        'https://example.com/posts/keep.jpg',
      ]);
    });

    it('w 描述符优先于 x 描述符', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="a.jpg 2x, b.jpg 300w">')).toEqual([
        'https://example.com/posts/b.jpg',
      ]);
    });

    it('首尾多余逗号与逗号前空格', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset=",a.jpg 1x , b.jpg 2x,">')).toEqual([
        'https://example.com/posts/b.jpg',
      ]);
    });

    it('空描述符视为 1x，同分取先出现者', () => {
      expect(imagesFromSelectedImg('<img src="/orig.jpg" srcset="a.jpg 1x, b.jpg">')).toEqual([
        'https://example.com/posts/a.jpg',
      ]);
    });

    it('srcset 为 data: 占位时回退 data-srcset', () => {
      expect(
        imagesFromSelectedImg(
          '<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" srcset="data:image/gif;base64,R0lGODlhAQABAAAAACw= 1x" data-srcset="/real-640.jpg 640w, /real-1280.jpg 1280w">',
        ),
      ).toEqual(['https://example.com/real-1280.jpg']);
    });
  });

  it('焦点在 iframe 上时按无选区处理（顶层残留旧选区不算）', () => {
    setupPage('<p id="p">顶层残留的旧选区</p><iframe id="frame"></iframe>');
    selectNodes(document.getElementById('p')!);
    (document.getElementById('frame') as HTMLIFrameElement).focus();
    expect(document.activeElement?.tagName.toLowerCase()).toBe('iframe');
    expect(detectPageSelection()).toEqual({ hasSelection: false, chars: 0 });
    const res = extractSelectionFromLiveDocument(document, window);
    expect(res).toMatchObject({ ok: false, noSelection: true });
  });

  it('选区容器位于惰性文档而非页面 document', () => {
    setupPage('<p id="p">懒图 <img data-src="lazy.jpg" src=""></p>');
    selectNodes(document.getElementById('p')!);
    const spy = vi.spyOn(document.implementation, 'createHTMLDocument');
    try {
      const res = extractSelectionFromLiveDocument(document, window);
      expect(res.ok).toBe(true);
      expect(spy).toHaveBeenCalledTimes(1);
      const inertDoc = spy.mock.results[0]!.value as Document;
      expect(inertDoc).not.toBe(document);
      // hydrate 写 src 发生在惰性文档里，baseUrl 补全不受影响；页面里的 img 保持原样
      expect(inertDoc.querySelector('img')!.getAttribute('src')).toBe('https://example.com/posts/lazy.jpg');
      expect(document.querySelector('img')!.getAttribute('src')).toBe('');
    } finally {
      spy.mockRestore();
    }
  });

  it('不改动真实页面 DOM', () => {
    setupPage('<p id="p">原文 <a href="rel">链接</a> <img data-src="x.jpg" src=""></p>');
    selectNodes(document.getElementById('p')!);
    extractSelectionFromLiveDocument(document, window);
    expect(document.querySelector('a')!.getAttribute('href')).toBe('rel');
    expect(document.querySelector('img')!.getAttribute('src')).toBe('');
  });

  it('无选区 / 折叠选区 / 纯空白选区 → noSelection', () => {
    setupPage('<p id="p">一些文字</p><p id="blank">   </p>');

    const none = extractSelectionFromLiveDocument(document, window);
    expect(none).toEqual({ ok: false, noSelection: true, error: NO_SELECTION_ERROR });

    const collapsed = document.createRange();
    collapsed.setStart(document.getElementById('p')!.firstChild!, 2);
    collapsed.collapse(true);
    window.getSelection()!.addRange(collapsed);
    const collapsedRes = extractSelectionFromLiveDocument(document, window);
    expect(collapsedRes).toMatchObject({ ok: false, noSelection: true });

    selectNodes(document.getElementById('blank')!);
    const blankRes = extractSelectionFromLiveDocument(document, window);
    expect(blankRes).toMatchObject({ ok: false, noSelection: true });
  });

  it('焦点在 textarea 内时按无选区处理', () => {
    setupPage('<p id="p">页面文字</p><textarea id="ta">输入框里的文字</textarea>');
    selectNodes(document.getElementById('p')!);
    const textarea = document.getElementById('ta') as HTMLTextAreaElement;
    textarea.focus();
    expect(detectPageSelection()).toEqual({ hasSelection: false, chars: 0 });
    const res = extractSelectionFromLiveDocument(document, window);
    expect(res).toMatchObject({ ok: false, noSelection: true });
  });

  it('多个 Range 依次拼接', () => {
    setupPage(`
      <p id="a">第一个选区的段落。</p>
      <p id="skip">中间未选中的段落。</p>
      <p id="b">第二个选区的段落，含 <a href="/x">链接</a>。</p>
    `);
    const rangeA = document.createRange();
    rangeA.selectNode(document.getElementById('a')!);
    const rangeB = document.createRange();
    rangeB.selectNode(document.getElementById('b')!);

    const res = extractSelectionFromLiveDocument(document, fakeWindowWithRanges([rangeA, rangeB]));
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const md = res.article.markdown;
    expect(md).toContain('第一个选区的段落');
    expect(md).toContain('第二个选区的段落');
    expect(md).toContain('[链接](https://example.com/x)');
    expect(md).not.toContain('中间未选中');
    expect(md.indexOf('第一个选区')).toBeLessThan(md.indexOf('第二个选区'));
  });
});

describe('detectPageSelection', () => {
  it('返回去空白后的字数', () => {
    setupPage('<p id="p">你好 world</p>');
    selectNodes(document.getElementById('p')!);
    expect(detectPageSelection()).toEqual({ hasSelection: true, chars: 7 });
  });

  it('无选区返回 false', () => {
    setupPage('<p id="p">你好</p>');
    expect(detectPageSelection()).toEqual({ hasSelection: false, chars: 0 });
  });
});

describe('collectPageImages selectionOnly', () => {
  it('只返回选区内的图片（含 background-image）', async () => {
    setupPage(`
      <p id="out1"><img src="/outside-1.jpg" alt="外"></p>
      <div id="sel">
        <p>选区文字</p>
        <img src="/inside.jpg" alt="内">
        <div data-test-width="400" data-test-height="300" style="background-image: url('/inside-bg.jpg')"></div>
      </div>
      <p id="out2"><img src="/outside-2.jpg"></p>
      <div data-test-width="400" data-test-height="300" style="background-image: url('/outside-bg.jpg')"></div>
    `);
    selectNodes(document.getElementById('sel')!);

    const result = await collectPageImages({ selectionOnly: true });
    expect(result.images.map((img) => img.url)).toEqual([
      'https://example.com/inside.jpg',
      'https://example.com/inside-bg.jpg',
    ]);
  });

  it('选区模式下没有选区时一张都不返回', async () => {
    setupPage('<img src="/a.jpg">');
    const result = await collectPageImages({ selectionOnly: true });
    expect(result.images).toEqual([]);
  });

  it('不开 selectionOnly 时仍返回整页图片', async () => {
    setupPage('<p id="p">文字</p><img src="/a.jpg"><img src="/b.jpg">');
    selectNodes(document.getElementById('p')!);
    const result = await collectPageImages({ scroll: false });
    expect(result.images).toHaveLength(2);
  });
});

/* ================================================================== */
/* 划选剪藏 × X 专项优化共存                                              */
/* ================================================================== */

describe('划选剪藏与 X 专项优化共存', () => {
  const tweet = (id: string, body: string): string => `
    <article data-testid="tweet">
      <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
      <a href="/alice/status/${id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
      <div data-testid="tweetText"><span>${body}</span></div>
    </article>`;

  function setupXPage(): void {
    document.head.innerHTML = `<title>长串 / X</title><base href="https://x.com/alice/status/1">`;
    document.body.innerHTML = `${tweet('1', '第一条推文正文')}${tweet('2', '第二条推文正文')}<p id="pick">用户真正选中的这一句话。</p>`;
  }

  it('X 页面有选区时只提取选区，不触发长串滚动', () => {
    setupXPage();
    const scrollTo = vi.spyOn(window, 'scrollTo').mockImplementation(() => undefined);
    const info = detectPageSelection(document, window);
    expect(info.hasSelection).toBe(false);

    selectNodes(document.querySelector('#pick')!);
    expect(detectPageSelection(document, window).hasSelection).toBe(true);

    const result = extractSelectionFromLiveDocument(document, window);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('用户真正选中的这一句话');
    expect(result.article.markdown).not.toContain('第一条推文正文');
    expect(result.article.xMeta).toBeUndefined();
    expect(scrollTo).not.toHaveBeenCalled();
    scrollTo.mockRestore();
  });

  it('X 页面无选区时退回 X 专项整页提取，仍带长串识别结果', async () => {
    setupXPage();
    window.getSelection()?.removeAllRanges();
    const none = extractSelectionFromLiveDocument(document, window);
    expect(none.ok).toBe(false);
    if (none.ok) return;
    expect(none.noSelection).toBe(true);

    // 活页面 URL 来自 window.location，这里换成真实 X 地址的假窗口
    const scrollTo = vi.fn();
    const fakeWindow = {
      location: { href: 'https://x.com/alice/status/1' },
      getSelection: () => window.getSelection(),
      scrollY: 0,
      scrollTo,
      innerHeight: 800,
    } as unknown as Window;
    const page = await extractArticleFromLiveDocumentAsync(document, fakeWindow, { expandThread: false });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    expect(page.article.xMeta?.kind).toBe('thread');
    expect(page.article.xMeta?.count).toBe(2);
    expect(page.article.markdown).toContain('第一条推文正文');
    expect(scrollTo).not.toHaveBeenCalled();
  });
});


describe('X 面板与选区模式的状态同步', () => {
  it('X 识别先完成、选区检测后到时，面板必须收起', () => {
    // detectXPage() 先写入 xKind，detectCaptureMode() 之后才把 mode 设为 selection
    expect(shouldShowXPanel({ xKind: 'thread', tabView: 'article', mode: 'page' })).toBe(true);
    expect(shouldShowXPanel({ xKind: 'thread', tabView: 'article', mode: 'selection' })).toBe(false);
  });

  it('非 X 页面、图片页或长文章详情都不显示 X 面板', () => {
    expect(shouldShowXPanel({ xKind: null, tabView: 'article', mode: 'page' })).toBe(false);
    expect(shouldShowXPanel({ xKind: 'post', tabView: 'images', mode: 'page' })).toBe(false);
    expect(shouldShowXPanel({ xKind: 'article', tabView: 'article', mode: 'selection' })).toBe(false);
    expect(shouldShowXPanel({ xKind: 'article', tabView: 'article', mode: 'page' })).toBe(true);
  });

  it('空白选区右键不进入保存流程，不会留下加载徽标', () => {
    expect(hasUsableSelectionText('   \n\t ')).toBe(false);
    expect(hasUsableSelectionText('')).toBe(false);
    expect(hasUsableSelectionText(null)).toBe(false);
    expect(hasUsableSelectionText('  有内容  ')).toBe(true);
  });
});
