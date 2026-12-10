// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  articleImages,
  biliPageKind,
  biliPublishedAt,
  renderBiliArticle,
} from '../src/lib/sites/bilibili';
import { bilibiliSiteAdapter } from '../src/lib/sites/bilibili';
import { readMainWorldState } from '../src/lib/sites/mainWorld';
import { findAdapter } from '../src/lib/sites/registry';

const VIDEO_URL = 'https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333.999';
const BANGUMI_URL = 'https://www.bilibili.com/bangumi/play/ep123456';

describe('哔哩哔哩档位 A', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('视频 / 番剧页不再被 B 站适配器接管，回退通用提取', () => {
    expect(biliPageKind(VIDEO_URL)).toBeNull();
    expect(biliPageKind(BANGUMI_URL)).toBeNull();
    expect(bilibiliSiteAdapter.matchUrl(VIDEO_URL)).toBe(false);
    expect(bilibiliSiteAdapter.matchUrl(BANGUMI_URL)).toBe(false);
    expect(bilibiliSiteAdapter.probe(document, VIDEO_URL)).toBeNull();
    expect(findAdapter(VIDEO_URL)).toBeNull();
    expect(findAdapter(BANGUMI_URL)).toBeNull();
  });

  it('专栏与图文动态保持接管', () => {
    expect(biliPageKind('https://www.bilibili.com/read/cv123')).toBe('column');
    expect(biliPageKind('https://www.bilibili.com/opus/123')).toBe('opus');
    expect(biliPageKind('https://t.bilibili.com/123')).toBe('opus');
    expect(bilibiliSiteAdapter.matchUrl('https://www.bilibili.com/read/cv123')).toBe(true);
    expect(findAdapter('https://www.bilibili.com/opus/123')?.id).toBe('bilibili');
  });

  it('动态外层同时收正文与 bili-album，懒图 data-src 不漏且评论不串入', () => {
    document.body.innerHTML = `
      <div class="opus-detail">
        <div class="opus-module-content">
          <p>动态正文</p>
          <blockquote><p>引用一段</p></blockquote>
          <ul><li><p>条目一</p></li></ul>
          <div class="bili-album"><img data-src="//i0.hdslb.com/bfs/album/a.jpg@800w_600h.webp"></div>
        </div>
        <div id="comment">
          <p>评论内容</p>
          <img src="//i0.hdslb.com/comment.jpg">
        </div>
      </div>`;
    const result = renderBiliArticle(document, 'https://www.bilibili.com/opus/123#reply', 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('动态正文');
    expect(md).toContain('https://i0.hdslb.com/bfs/album/a.jpg');
    expect(md).not.toContain('评论内容');
    expect(md).not.toContain('comment.jpg');
    expect(md.match(/引用一段/g)).toHaveLength(1);
    expect(md.match(/条目一/g)).toHaveLength(1);
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/opus/123');
  });

  it('老动态没有 p 块时按行回退正文', () => {
    document.body.innerHTML = `
      <div class="bili-dyn-item__main">
        <div class="bili-rich-text"><div>老动态第一行</div><div>老动态第二行</div></div>
      </div>`;
    const result = renderBiliArticle(document, 'https://t.bilibili.com/123', 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('老动态第一行');
    expect(result.article.markdown).toContain('老动态第二行');
  });

  it('专栏正文容器里残留的浮动目录不会进入纯净阅读', () => {
    document.body.innerHTML = `
      <div class="opus-module-content">
        <div class="opus-toc opus-toc--expanded">
          <div class="opus-toc__panel"><span class="opus-toc__label">目录</span><a class="opus-toc__entry" href="#a">阿戈尔一图流</a></div>
        </div>
        <h1 class="opus-module-title">阿戈尔（带灵巧）摆法一图流与食用建议</h1>
        <p>昆图斯阿戈尔一图流与食用建议</p>
      </div>`;
    const result = renderBiliArticle(document, 'https://www.bilibili.com/read/cv53918931', 'column', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('昆图斯阿戈尔一图流与食用建议');
    expect(result.article.markdown).not.toContain('目录');
  });

  it('专栏与动态离线正文，去压缩后缀并屏蔽评论区', () => {
    document.body.innerHTML = `
      <h1>专栏标题</h1>
      <div class="up-name">专栏作者</div>
      <div id="read-article-holder">
        <p>第一段正文</p><p>第二段正文</p>
        <img src="//i0.hdslb.com/bfs/article/a.jpg@800w_600h.webp">
      </div>
      <div class="comment-wrapper"><img src="//i0.hdslb.com/comment.jpg"><p>评论内容</p></div>`;
    const result = renderBiliArticle(document, 'https://www.bilibili.com/read/cv123', 'column', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.html).toBe('');
    expect(result.article.markdown).toContain('第一段正文');
    expect(result.article.markdown).toContain('https://i0.hdslb.com/bfs/article/a.jpg');
    expect(result.article.markdown).not.toContain('评论内容');
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/read/cv123');
    expect(bilibiliSiteAdapter.probe(document, 'https://www.bilibili.com/read/cv123')?.pageKind).toBe(
      'column',
    );
    expect(bilibiliSiteAdapter.probe(document, 'https://www.bilibili.com/read/cv123')?.toggle).toBeUndefined();
  });
});

describe('B 站专栏 / 动态真页保真回归', () => {
  const OPUS_URL = 'https://www.bilibili.com/opus/1270745157787975716';
  const OPUS_HTML = `<!doctype html><html><head><meta charset="utf-8"><title>阿戈尔一图流</title></head><body>
    <div class="opus-detail">
      <div class="opus-module-top"><div class="opus-module-top__album__cover">
        <img src="//i0.hdslb.com/bfs/new_dyn/cover.jpg@1416w_798h_1c">
      </div></div>
      <div class="opus-module-title"><span class="opus-module-title__text">阿戈尔一图流</span></div>
      <div class="opus-module-author">
        <div class="opus-module-author__avatar"><div class="b-img">
          <img src="//i0.hdslb.com/bfs/face/member/noface.jpg@96w_96h_1c" class="b-img__inner">
        </div></div>
        <div class="opus-module-author__name">逍遥闲庭</div>
        <div class="opus-module-author__pub">
          <div class="opus-module-author__pub__text">2026年11月15日 09:40</div>
        </div>
      </div>
      <div class="opus-module-content">
        <p>第一段：先放一张站位图。</p>
        <div class="opus-para-pic"><div class="bili-dyn-pic__img">
          <img src="//i0.hdslb.com/bfs/new_dyn/first.jpg@1192w">
        </div></div>
        <p>第二段：下面是干员配置。</p>
        <div class="opus-para-pic"><div class="bili-dyn-pic__img">
          <img data-src="//i0.hdslb.com/bfs/new_dyn/second.jpg@1192w">
        </div></div>
        <p>第三段：结尾补充。</p>
      </div>
    </div></body></html>`;

  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('配图按 DOM 顺序与正文段落交错，不再整块堆到文末', () => {
    document.body.innerHTML = OPUS_HTML;
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md.indexOf('第一段')).toBeGreaterThanOrEqual(0);
    expect(md.indexOf('第一段')).toBeLessThan(md.indexOf('first.jpg'));
    expect(md.indexOf('first.jpg')).toBeLessThan(md.indexOf('第二段'));
    expect(md.indexOf('第二段')).toBeLessThan(md.indexOf('second.jpg'));
    expect(md.indexOf('second.jpg')).toBeLessThan(md.indexOf('第三段'));
    expect(result.article.inlineImages).toContain('https://i0.hdslb.com/bfs/new_dyn/first.jpg');
    expect(result.article.inlineImages).toContain('https://i0.hdslb.com/bfs/new_dyn/second.jpg');
  });

  it('UP 主头像与挂件不进入正文配图、inlineImages 与快照下载清单', async () => {
    document.body.innerHTML = OPUS_HTML;
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.inlineImages.some((url) => url.includes('/bfs/face/'))).toBe(false);
    expect(result.article.markdown).not.toContain('noface');
    expect(result.article.snapshotHtml).not.toContain('/bfs/face/');
    expect(articleImages(document, 'opus').some((url) => url.includes('/bfs/face/'))).toBe(false);
    const collected = await bilibiliSiteAdapter.collectImages?.(document, window, OPUS_URL, {});
    expect(collected?.images.some((image) => image.url.includes('/bfs/face/'))).toBe(false);
    expect(collected?.images.map((image) => image.url)).toContain(
      'https://i0.hdslb.com/bfs/new_dyn/first.jpg',
    );
  });

  it('从 opus 作者模块的中文日期提取 published_at', () => {
    document.body.innerHTML = OPUS_HTML;
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null);
    expect(result.ok && result.article.published_at).toBe('2026-11-15');
    expect(biliPublishedAt(document)).toBe('2026-11-15');
  });

  it('页面没有日期文本时用主世界 pub_ts 兜底，并开启主世界采样', () => {
    document.body.innerHTML =
      '<div class="opus-detail"><div class="opus-module-content"><p>只有正文</p></div></div>';
    expect(bilibiliSiteAdapter.needsMainWorldState?.(OPUS_URL)).toBe(true);
    const result = renderBiliArticle(document, OPUS_URL, 'opus', { opusPubTs: 1794706813 });
    expect(result.ok && result.article.published_at).toBe('2026-11-15');
  });

  it('readMainWorldState 从 __INITIAL_STATE__ 读出 opus 发布时间戳', () => {
    const win = window as unknown as Record<string, unknown>;
    win.__INITIAL_STATE__ = {
      detail: {
        modules: [
          { module_type: 'MODULE_TYPE_TITLE', module_title: { text: '标题' } },
          { module_type: 'MODULE_TYPE_AUTHOR', module_author: { pub_ts: '1794706813' } },
        ],
      },
    };
    try {
      const state = readMainWorldState('bilibili');
      expect(state?.opusPubTs).toBe('1794706813');
    } finally {
      delete win.__INITIAL_STATE__;
    }
  });
});
