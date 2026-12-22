// @vitest-environment jsdom
/**
 * 特殊工况离线质量检查：
 * 1. Chrome 网页翻译后的 DOM（font 壳、flex 内 <br>、译文标题/代码）；
 * 2. print 样式页（inline media=print / @media print / link media=print）；
 * 3. 长表格 + 多图轮播（30 行表格、5 张轮播原图顺序、缩略图/控制条隔离）；
 * 4. 登录墙清晰提示（知乎登录弹窗，不产出正文/图片/快照）；
 * 5. 微信图床防盗链 + 部分失败反馈（Referer、tp=webp 降级候选、逐项原因）。
 */
import { describe, expect, it, vi } from 'vitest';
import {
  buildPayload,
  expectAbsent,
  expectArticle,
  expectOrder,
  fakeXWindow,
  loadPage,
  markdownImageTargets,
} from './helpers';
import {
  CAROUSEL_IMAGES,
  CAROUSEL_ROWS,
  CAROUSEL_TITLE,
  HOTLINK_IMAGES,
  HOTLINK_PAGE_TITLE,
  PRINT_ONLY_COLOR,
  PRINT_SCREEN_MARKER,
  SPECIAL_URLS,
  TRANSLATE_CODE_L1,
  TRANSLATE_CODE_L2,
  TRANSLATE_FLEX_P1,
  TRANSLATE_FLEX_P2,
  TRANSLATE_P1,
  TRANSLATE_P2,
  TRANSLATE_TITLE,
  ZHIHU_LOGIN_ERROR,
  ZHIHU_LOGIN_PROBE_HINT,
  buildLongTableCarouselPage,
  buildPrintStyleKitchenSinkPage,
  buildTranslatedPage,
  buildWechatHotlinkPage,
  buildZhihuLoginWallPage,
} from './special-fixtures';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';
import { deliverCaptureWithReport, type DeliverDeps } from '../../src/lib/captureFlow';
import {
  enrichPayloadWithImageBytes,
  fallbackImageUrlCandidates,
  refererForImage,
} from '../../src/lib/imageFetch';
import { runInlineExtraction } from '../../src/lib/inlineExtract';
import { partialSaveDetail, planImagesSaveResult } from '../../src/lib/partialSave';
import { zhihuLoginRestricted, zhihuSiteAdapter } from '../../src/lib/sites/zhihu';
import { buildSnapshotDocument } from '../../src/lib/snapshot';
import type { CaptureReport } from '../../src/lib/types';

async function extractSpecial(html: string, url: string) {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false });
}

function snapshotOf(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function snapshotCss(html: string): string {
  return snapshotOf(html).querySelector('style[data-fullfold-snapshot]')?.textContent ?? '';
}

function topLevelCss(css: string): string {
  let out = '';
  let i = 0;
  while (i < css.length) {
    if (/^@media\b/i.test(css.slice(i))) {
      const open = css.indexOf('{', i);
      if (open === -1) break;
      let depth = 0;
      let j = open;
      for (; j < css.length; j += 1) {
        if (css[j] === '{') depth += 1;
        else if (css[j] === '}') {
          depth -= 1;
          if (depth === 0) {
            j += 1;
            break;
          }
        }
      }
      i = j;
      continue;
    }
    out += css[i];
    i += 1;
  }
  return out;
}

function countOccurrences(text: string, needle: string): number {
  return text.split(needle).length - 1;
}

describe('特殊工况：Chrome 网页翻译后的 DOM', () => {
  it('Substack 站点适配路径：译文标题/段落/代码缩进完整，不重复不丢句', async () => {
    const article = expectArticle(
      await extractSpecial(buildTranslatedPage(), SPECIAL_URLS.translate),
    );
    expect(article.title).toBe(TRANSLATE_TITLE);
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-01');
    for (const phrase of [TRANSLATE_P1, TRANSLATE_P2, TRANSLATE_FLEX_P1, TRANSLATE_FLEX_P2]) {
      expect(article.markdown).toContain(phrase);
      expect(countOccurrences(article.markdown, phrase)).toBe(1);
    }
    expect(article.markdown).toContain(`${TRANSLATE_CODE_L1}\n${TRANSLATE_CODE_L2}`);
    expectAbsent(article.markdown, ['<font', '</font>', '订阅示例', '翻译后的评论噪音']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(TRANSLATE_TITLE);
    expect(snapshot).toContain(TRANSLATE_P1);
    expect(snapshot).not.toContain('翻译后的评论噪音不应进入正文');
  });

  it('通用路径：Flex 容器内翻译插入的 <br> 不把译文拆碎，DOM 克隆不丢文本', async () => {
    const article = expectArticle(
      await extractSpecial(buildTranslatedPage(), 'https://example.org/translated-example-post'),
    );
    for (const phrase of [TRANSLATE_P1, TRANSLATE_P2, TRANSLATE_FLEX_P1, TRANSLATE_FLEX_P2]) {
      expect(article.markdown).toContain(phrase);
    }
    expectAbsent(article.markdown, ['<font', '</font>']);
    expect(article.snapshotHtml ?? '').toContain(TRANSLATE_P1);
  });
});

describe('特殊工况：print 样式页（media=print / @media print / link）', () => {
  it('print 规则全部留在 @media print 或 media=print 链接里，屏幕顶层样式不含压窄规则', async () => {
    const html = buildPrintStyleKitchenSinkPage();
    const article = expectArticle(await extractSpecial(html, SPECIAL_URLS.print));
    const snapshot = article.snapshotHtml ?? '';
    const css = snapshotCss(snapshot);
    const top = topLevelCss(css);
    expect(top).toContain('.article-main');
    expect(top).toContain('max-width: 820px');
    expect(top).toContain(PRINT_SCREEN_MARKER);
    expect(top).not.toMatch(/width:\s*620px/);
    expect(top).not.toMatch(/max-width:\s*420px/);
    expect(top).not.toContain(PRINT_ONLY_COLOR);
    expect(css).toMatch(/@media print\s*\{[\s\S]*width:\s*620px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*max-width:\s*420px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*max-width:\s*460px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*rgb\(220, 38, 38\)/);

    const parsed = snapshotOf(snapshot);
    const printLink = parsed.querySelector('link[href="https://example.org/print-only.css"]');
    expect(printLink).not.toBeNull();
    expect(printLink?.getAttribute('media')).toBe('print');
    expect(parsed.querySelector('style#print-only-inline')).toBeNull();
    expect(parsed.querySelector('style#print-at-rule')).toBeNull();
    expect(parsed.querySelector('style#print-screen')).toBeNull();
    expect(parsed.querySelector('style[data-fullfold-snapshot]')?.textContent).toContain(
      PRINT_SCREEN_MARKER,
    );
  });

  it('直接构建快照也不把 jsdom 计算样式里的 print 颜色烘焙成 body 兜底', () => {
    const doc = loadPage(buildPrintStyleKitchenSinkPage());
    const snapshot = buildSnapshotDocument(doc, SPECIAL_URLS.print);
    const css = snapshotCss(snapshot.html);
    const top = topLevelCss(css);
    expect(top).not.toContain(PRINT_ONLY_COLOR);
    expect(top).not.toMatch(/body\s*\{[^}]*width:\s*620px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*width:\s*620px/);
  });

  it('注入假 matchMedia 时锁定真实浏览器分支：保留计算样式 html/body 兜底', () => {
    const doc = loadPage(`<!doctype html><html><head>
      <style>body{background:rgb(1, 2, 3);color:rgb(4, 5, 6);font-family:serif}</style>
      </head><body><p>正文</p></body></html>`);
    const without = buildSnapshotDocument(doc, 'https://example.org/matchmedia');
    expect(snapshotCss(without.html)).not.toMatch(/html\{background-color:/);
    const win = doc.defaultView as (Window & { matchMedia?: unknown }) | null;
    expect(win).not.toBeNull();
    if (!win) return;
    const originalMatchMedia = Object.getOwnPropertyDescriptor(win, 'matchMedia');
    Object.defineProperty(win, 'matchMedia', {
      configurable: true,
      value: () => ({ matches: false, media: '', addListener: () => undefined, removeListener: () => undefined }),
    });
    try {
      const withFake = buildSnapshotDocument(doc, 'https://example.org/matchmedia');
      const css = snapshotCss(withFake.html);
      expect(css).toMatch(/html\{background-color:/);
      expect(css).toMatch(/body\{background-color:rgb\(1, 2, 3\)/);
      expect(css).toMatch(/body\{[^}]*color:rgb\(4, 5, 6\)/);
    } finally {
      if (originalMatchMedia) {
        Object.defineProperty(win, 'matchMedia', originalMatchMedia);
      } else {
        delete (win as { matchMedia?: unknown }).matchMedia;
      }
    }
  });
});

describe('特殊工况：长表格 + 多图轮播', () => {
  it('30 行表格按序完整保留，5 张轮播原图顺序准确，缩略图/控制条/评论隔离', async () => {
    const article = expectArticle(
      await extractSpecial(buildLongTableCarouselPage(), SPECIAL_URLS.carousel),
    );
    expect(article.title).toBe(CAROUSEL_TITLE);
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-02');
    expect(article.markdown).toContain('摘要：本页包含 5 张轮播原图与 30 行长表格');
    for (const row of CAROUSEL_ROWS) {
      expect(article.markdown).toContain(row.code);
      expect(article.markdown).toContain(row.city);
      expect(article.markdown).toContain(row.note);
    }
    expectOrder(article.markdown, [
      'R01',
      'R02',
      'R15',
      'R29',
      'R30',
      '表格结束标记：第 30 行之后仍保留这一句。',
    ]);
    expect(markdownImageTargets(article.markdown)).toEqual([...CAROUSEL_IMAGES]);
    expect(article.inlineImages).toEqual([...CAROUSEL_IMAGES]);
    expect(article.cover).toBe(CAROUSEL_IMAGES[0]);
    expectAbsent(article.markdown, ['缩略图', '上一张', '下一张', '1 / 5', '评论区噪音']);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(CAROUSEL_TITLE);
    expect(snapshot).toContain('R30');
    const body = snapshotOf(snapshot).body;
    expect(body.querySelector('.carousel-thumbnails')).toBeNull();
    expect(body.querySelector('.carousel-controls')).toBeNull();
    expect(body.querySelector('.submission-comments')).toBeNull();
    expectAbsent(body.textContent ?? '', ['缩略图', '上一张', '下一张', '评论区噪音']);
  });
});

describe('特殊工况：登录受限清晰提示', () => {
  it('知乎登录墙：probe 提示先登录，提取返回明确文案且不产出图片/快照', async () => {
    const doc = loadPage(buildZhihuLoginWallPage());
    expect(zhihuLoginRestricted(doc)).toBe(true);
    const probe = zhihuSiteAdapter.probe(doc, SPECIAL_URLS.zhihuLogin, null);
    expect(probe?.description).toBe(ZHIHU_LOGIN_PROBE_HINT);
    const result = await zhihuSiteAdapter.extractArticle(
      doc,
      fakeXWindow(SPECIAL_URLS.zhihuLogin),
      SPECIAL_URLS.zhihuLogin,
      {},
    );
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.error).toBe(ZHIHU_LOGIN_ERROR);
    expect(doc.querySelectorAll('img').length).toBeGreaterThan(0);
    expect('snapshotHtml' in result).toBe(false);

    // 页内一键按钮路径也走同一登录墙明确提示，而不是泛化空文文案。
    const inline = await runInlineExtraction(doc, window, {
      site: 'zhihu',
      kind: 'zhihu-article',
      selector: '.signFlowModal',
      pageUrl: SPECIAL_URLS.zhihuLogin,
      pageTitle: '示例问题标题 - 知乎',
    });
    expect(inline.ok).toBe(false);
    if (!inline.ok) expect(inline.error).toBe(ZHIHU_LOGIN_ERROR);
  });
});

describe('特殊工况：防盗链图片与部分失败反馈', () => {
  it('微信图床 Referer / tp=webp 降级候选保留，部分成功判 saved 并逐项说明失败原因', async () => {
    const article = expectArticle(
      await extractSpecial(buildWechatHotlinkPage(), SPECIAL_URLS.wechatHotlink),
    );
    expect(article.title).toBe(HOTLINK_PAGE_TITLE);
    expect(article.author ?? '').toContain('alice');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.markdown).toContain('第一段示例正文：微信图床需要正确 Referer');
    expect(article.markdown).toContain('第二段示例正文：结尾段落仍应完整。');
    expect(article.inlineImages).toEqual([...HOTLINK_IMAGES]);
    expect(markdownImageTargets(article.markdown)).toEqual([...HOTLINK_IMAGES]);
    expectAbsent(article.markdown, ['广告区', '隐藏引导噪音', '点赞 在看']);

    expect(refererForImage(HOTLINK_IMAGES[0], SPECIAL_URLS.wechatHotlink)).toBe(
      'https://mp.weixin.qq.com/',
    );
    expect(fallbackImageUrlCandidates(HOTLINK_IMAGES[2], [])).toContain(
      `${HOTLINK_IMAGES[2]}&tp=webp`,
    );

    const payload = buildPayload(article, SPECIAL_URLS.wechatHotlink, HOTLINK_PAGE_TITLE);
    const attempted = article.inlineImages.map((url) => ({
      url,
      alt: '',
      caption: '',
      width: 720,
      height: 360,
    }));
    const report: CaptureReport = {
      accepted: 2,
      duplicates: 0,
      failed: [{ url: HOTLINK_IMAGES[2], reason: 'http_403' }],
      items: ['wechat-item-1'],
    };
    const plan = planImagesSaveResult(attempted, report);
    expect(plan.kind).toBe('partial');
    expect(plan.savedCount).toBe(2);
    expect(plan.unsavedCount).toBe(1);
    expect(plan.retryable).toBe(true);
    expect(plan.retryImages.map((image) => image.url)).toEqual([HOTLINK_IMAGES[2]]);
    expect(plan.reason).toBe('原网页拒绝了这次图片访问（可能需要登录或稍后再试）');
    const detail = partialSaveDetail(plan.savedCount, plan.unsavedCount, plan.reason, plan.retryable);
    expect(detail).toContain('已保存 2 张，未保存 1 张');
    expect(detail).toContain('未保存原因：原网页拒绝了这次图片访问（可能需要登录或稍后再试）。');

    const announced: Array<{ message: string; ok: boolean; tabId: number | null }> = [];
    const enqueueOffline = vi.fn(async () => 1);
    const deps: DeliverDeps = {
      loadToken: async () => 'token-1',
      probeBridge: async () => ({ ok: true, port: 47800 }),
      sendCapture: async () => ({ ok: true, report }),
      enqueueOffline,
      afterQueue: async () => undefined,
      clearToken: async () => undefined,
      checkLimits: () => null,
      announce: async (_notice, message, ok, tabId) => {
        announced.push({ message, ok, tabId });
      },
    };
    const delivered = await deliverCaptureWithReport(payload, '已保存文章', 42, deps);
    expect(delivered.outcome).toBe('saved');
    expect(delivered.report).toEqual(report);
    expect(enqueueOffline).not.toHaveBeenCalled();
    expect(announced).toHaveLength(1);
    expect(announced[0]).toMatchObject({ ok: true, tabId: 42 });
    expect(announced[0].message).toBe('已保存文章：新增 2，失败 1。');
  });

  it('本地 mock fetch 403 贯通：真实抓取 2 成功 1 失败 → 部分失败报告 → 可重试明细', async () => {
    const article = expectArticle(
      await extractSpecial(buildWechatHotlinkPage(), SPECIAL_URLS.wechatHotlink),
    );
    const payload = buildPayload(article, SPECIAL_URLS.wechatHotlink, HOTLINK_PAGE_TITLE);
    const fetchCalls: string[] = [];
    const pngBytes = new Uint8Array([
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d,
    ]);
    const mockFetch = (async (input: RequestInfo | URL) => {
      const url =
        typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      fetchCalls.push(url);
      if (url.includes('hotlink-three')) return new Response('', { status: 403 });
      return new Response(pngBytes, {
        status: 200,
        headers: { 'content-type': 'image/png' },
      });
    }) as typeof fetch;

    const enriched = await enrichPayloadWithImageBytes(
      payload,
      SPECIAL_URLS.wechatHotlink,
      undefined,
      { fetch: mockFetch },
    );
    // payload 图集 = 封面图 + 3 张正文图；只有第 3 张正文图被本地 mock 403。
    const inlineOffset = payload.images.findIndex((image) => image.url === HOTLINK_IMAGES[0]);
    expect(inlineOffset).toBeGreaterThanOrEqual(0);
    expect(enriched.total).toBe(payload.images.length);
    expect(enriched.localized).toBe(payload.images.length - 1);
    expect(enriched.failed).toEqual([{ url: HOTLINK_IMAGES[2], reason: 'http_403' }]);
    expect(fetchCalls).toEqual(
      expect.arrayContaining([HOTLINK_IMAGES[0], HOTLINK_IMAGES[1], HOTLINK_IMAGES[2], `${HOTLINK_IMAGES[2]}&tp=webp`]),
    );
    expect(enriched.payload.images[inlineOffset]?.data_base64).toMatch(/^data:image\/png;base64,/);
    expect(enriched.payload.images[inlineOffset + 1]?.data_base64).toMatch(/^data:image\/png;base64,/);
    expect(enriched.payload.images[inlineOffset + 2]?.data_base64).toBeUndefined();

    const report: CaptureReport = {
      accepted: 2,
      duplicates: 0,
      failed: enriched.failed,
      items: ['wechat-item-1'],
    };
    const attempted = article.inlineImages.map((url) => ({
      url,
      alt: '',
      caption: '',
      width: 720,
      height: 360,
    }));
    const plan = planImagesSaveResult(attempted, report);
    expect(plan.kind).toBe('partial');
    expect(plan.failedCount).toBe(1);
    expect(plan.unsavedCount).toBe(1);
    expect(plan.retryable).toBe(true);
    expect(plan.retryImages.map((image) => image.url)).toEqual([HOTLINK_IMAGES[2]]);
    expect(plan.reason).toBe('原网页拒绝了这次图片访问（可能需要登录或稍后再试）');

    const announced: Array<{ message: string; ok: boolean; tabId: number | null }> = [];
    const deps: DeliverDeps = {
      loadToken: async () => 'token-1',
      probeBridge: async () => ({ ok: true, port: 47800 }),
      sendCapture: async () => ({ ok: true, report }),
      enqueueOffline: vi.fn(async () => 1),
      afterQueue: async () => undefined,
      clearToken: async () => undefined,
      checkLimits: () => null,
      announce: async (_notice, message, ok, tabId) => {
        announced.push({ message, ok, tabId });
      },
    };
    const delivered = await deliverCaptureWithReport(enriched.payload, '已保存文章', 7, deps);
    expect(delivered.outcome).toBe('saved');
    expect(delivered.report?.failed).toEqual(enriched.failed);
    expect(announced[0]?.message).toBe('已保存文章：新增 2，失败 1。');
    // 说明：弹窗部分失败卡片的“稍后/重试”可关闭交互由既有 popup.test.ts 覆盖，
    // 本用例锁定离线抓取 → 403 部分失败报告 → 可重试明细与保存文案的完整数据链路。
  });
});
