// @vitest-environment jsdom
/**
 * 独立只读审查回归：B1-B5 阻断项与 M1-M4 顺手项。
 * 这些用例直接复现审查里给出的失败形态，防止修复回退。
 */
import { describe, expect, it } from 'vitest';
import { extractArticleFromLiveDocumentAsync } from '../src/lib/article';
import { collectXThreadLive, xTweetKey } from '../src/lib/x';
import {
  buildXSnapshotDocument,
  captureXTweetSlice,
} from '../src/lib/sites/xSnapshot';
import { buildXhsSnapshotDocument } from '../src/lib/sites/xhsSnapshot';
import { cleanBiliImage, renderBiliArticle } from '../src/lib/sites/bilibili';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotImages,
  posterFromMedia,
} from '../src/lib/sites/socialSnapshot';
import { buildSnapshotDocument } from '../src/lib/snapshot';

const X_URL = 'https://x.com/alice/status/100';
const XHS_NOTE_ID = '64f1a2b3c4d5e6f708091a2b';
const XHS_URL = `https://www.xiaohongshu.com/explore/${XHS_NOTE_ID}`;

function loadPage(html: string): Document {
  document.open();
  document.write(html);
  document.close();
  return document;
}

function parse(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function fakeXWindow(url: string): Window {
  return {
    location: { href: url },
    getSelection: () => window.getSelection(),
    scrollY: 0,
    scrollTo: () => undefined,
    innerHeight: 800,
  } as unknown as Window;
}

function tweetMarkup(input: { id: string; handle?: string; text: string; extra?: string }): string {
  const handle = input.handle ?? 'alice';
  return `<article data-testid="tweet">
    <div data-testid="User-Name"><span>${handle}</span><span>@${handle}</span></div>
    <a href="/${handle}/status/${input.id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
    <div data-testid="tweetText">${input.text}</div>
    ${input.extra ?? ''}
  </article>`;
}

describe('B1 跨主题根节点重置', () => {
  it('组合式快照清掉原页 html/body 的 class 与行内主题，兜底样式解锁滚动', () => {
    const doc = loadPage(`<!doctype html><html lang="zh" dir="ltr" class="dark"
      style="background:#000;color-scheme:dark"><head><title>暗色</title></head>
      <body class="fixed-layout" style="overflow:hidden;position:fixed;height:100%;background:#000;color:#fff">
      <main>原页</main></body></html>`);
    const snapshot = buildSnapshotDocument(doc, X_URL, {
      bodyHtml: '<div class="fullfold-snapshot"><p>主栏正文</p></div>',
      fallbackCss: SOCIAL_SNAPSHOT_FALLBACK_CSS,
    });
    const parsed = parse(snapshot.html);
    expect(parsed.documentElement.getAttribute('lang')).toBe('zh');
    expect(parsed.documentElement.getAttribute('dir')).toBe('ltr');
    expect(parsed.documentElement.getAttribute('class')).toBeNull();
    expect(parsed.documentElement.getAttribute('style')).toBeNull();
    expect(parsed.body.getAttribute('class')).toBeNull();
    expect(parsed.body.getAttribute('style')).toBeNull();
    expect(snapshot.html).toContain('overflow:auto');
    expect(snapshot.html).toContain('position:static');
  });

  it('小红书锁滚样式不会带进笔记快照', () => {
    const doc = loadPage(`<!doctype html><html><head><title>锁滚</title></head>
      <body class="note-open" style="overflow:hidden;position:fixed;height:100%">
      <div id="noteContainer"><div class="note-container">
        <div class="media-container"><img src="https://sns-webpic-qc.xhscdn.com/one.jpg"></div>
        <h1 id="detail-title">锁滚标题</h1><div id="detail-desc">正文</div>
      </div></div></body></html>`);
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '锁滚标题',
      desc: '正文',
      author: '阿岚',
      publishedAt: null,
      tags: [],
      images: ['https://sns-webpic-qc.xhscdn.com/one.jpg'],
      isVideo: false,
    });
    expect(snapshot).not.toBeNull();
    const parsed = parse(snapshot!.html);
    expect(parsed.documentElement.getAttribute('style')).toBeNull();
    expect(parsed.documentElement.getAttribute('class')).toBeNull();
    expect(parsed.body.getAttribute('style')).toBeNull();
    expect(parsed.body.getAttribute('class')).toBeNull();
  });
});

describe('B2 背景图不漏删、X 配图不重复下载', () => {
  it('被净化删掉的推荐块背景图不进入下载清单', () => {
    const doc = loadPage(`<!doctype html><html><head><title>正文页</title></head><body>
      <div class="content" style="background-image:url('https://img.example.com/content.jpg')">正文</div>
      <div class="ad" style="background-image:url('https://img.example.com/ad.jpg')">广告</div>
      </body></html>`);
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post', {
      fallbackCss: SOCIAL_SNAPSHOT_FALLBACK_CSS,
      includeLiveBackgrounds: false,
      sanitize: (clone) => clone.querySelector('.ad')?.remove(),
    });
    expect(snapshot.images).toContain('https://img.example.com/content.jpg');
    expect(snapshot.images).not.toContain('https://img.example.com/ad.jpg');
  });

  it('X 同一张配图的 img 与背景图都升级 orig，只下载一份', () => {
    const doc = loadPage(`<!doctype html><html><head><title>X</title></head><body>
      ${tweetMarkup({
        id: '100',
        text: '带配图的推文',
        extra: `<div data-testid="tweetPhoto">
          <img src="https://pbs.twimg.com/media/Abc123?format=jpg&amp;name=small" alt="配图">
          <div style="background-image:url('https://pbs.twimg.com/media/Abc123?format=jpg&amp;name=large')"></div>
        </div>`,
      })}
      </body></html>`);
    const article = doc.querySelector('article') as Element;
    const slice = captureXTweetSlice(article, X_URL);
    expect(slice).not.toBeNull();
    const snapshot = buildXSnapshotDocument(doc, X_URL, {
      kind: 'post',
      slices: [slice!.html],
      title: '标题',
      sourceUrl: X_URL,
    });
    expect(snapshot).not.toBeNull();
    expect(snapshot!.images).toHaveLength(1);
    expect(snapshot!.images[0]).toContain('name=orig');
    expect(snapshot!.html).not.toContain('name=small');
    expect(snapshot!.html).not.toContain('name=large');
  });
});

describe('B3 小红书无轮播容器时画廊位置', () => {
  it('全图插在标题/作者之外，不会被 40×40 圆头像样式压扁', () => {
    const doc = loadPage(`<!doctype html><html><head><title>无轮播</title></head><body>
      <div id="noteContainer"><div class="note-container">
        <div class="author-wrapper"><img class="avatar" src="https://sns-avatar-qc.xhscdn.com/avatar.jpg"><span class="username">阿岚</span></div>
        <h1 id="detail-title">没有轮播的笔记</h1>
        <div id="detail-desc"><span class="note-text">正文</span></div>
      </div></div></body></html>`);
    const images = [
      'https://sns-webpic-qc.xhscdn.com/a.jpg',
      'https://sns-webpic-qc.xhscdn.com/b.jpg',
    ];
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '没有轮播的笔记',
      desc: '正文',
      author: '阿岚',
      publishedAt: null,
      tags: [],
      images,
      isVideo: false,
    });
    expect(snapshot).not.toBeNull();
    const parsed = parse(snapshot!.html);
    const gallery = parsed.querySelector('[data-fullfold-gallery="1"]') as Element | null;
    expect(gallery).not.toBeNull();
    expect(gallery!.closest('.author-wrapper')).toBeNull();
    expect(gallery!.closest('h1')).toBeNull();
    expect(gallery!.querySelectorAll('img')).toHaveLength(2);
    expect(gallery!.parentElement?.classList.contains('note-container')).toBe(true);
  });
});

describe('B4 data: 占位图不再吞掉真实懒加载地址', () => {
  it('absolutizeSnapshotImages 跳过 data: 占位，读取 data-src', () => {
    const host = document.createElement('div');
    host.innerHTML = `<img src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"
      data-src="https://cdn.example.com/real.jpg" data-original="https://cdn.example.com/other.jpg">`;
    const out = absolutizeSnapshotImages(host, 'https://example.com/post', (url) => url);
    expect(out).toEqual(['https://cdn.example.com/real.jpg']);
    const img = host.querySelector('img') as HTMLImageElement;
    expect(img.getAttribute('src')).toBe('https://cdn.example.com/real.jpg');
    expect(img.hasAttribute('data-src')).toBe(false);
  });

  it('posterFromMedia 对 img / video 同样跳过 data: 占位', () => {
    const img = document.createElement('img');
    img.setAttribute('src', 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7');
    img.setAttribute('data-src', 'https://pbs.twimg.com/amplify_video_thumb/1/img/cover.jpg');
    expect(posterFromMedia(img, 'https://x.com/', (url) => url)).toBe(
      'https://pbs.twimg.com/amplify_video_thumb/1/img/cover.jpg',
    );

    const video = document.createElement('video');
    video.setAttribute('poster', 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7');
    video.setAttribute('data-src', 'https://cdn.example.com/poster.jpg');
    expect(posterFromMedia(video, 'https://x.com/', (url) => url)).toBe(
      'https://cdn.example.com/poster.jpg',
    );
  });
});

describe('B5 B 站整页快照的兜底样式顺序', () => {
  it('兜底样式排原页 CSS 之前，深色系统规则不能压掉专栏原色', () => {
    const doc = loadPage(`<!doctype html><html><head><meta charset="utf-8"><title>专栏</title>
      <style id="site-css">body{background:#fff;color:#222} #read-article-holder img{max-width:100%}</style>
      </head><body><div class="article-container"><h1>专栏标题</h1>
      <div id="read-article-holder"><p>正文段落</p><img src="https://i0.hdslb.com/bfs/article/a.jpg" alt="图"></div>
      </div></body></html>`);
    const result = renderBiliArticle(doc, 'https://www.bilibili.com/read/cv123', 'column', null, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const parsed = parse(result.article.snapshotHtml ?? '');
    const styles = Array.from(parsed.head.querySelectorAll('style'));
    const fallbackIndex = styles.findIndex((node) => node.getAttribute('data-fullfold-fallback') === '1');
    // 原页内联样式会被打包进 data-fullfold-snapshot，兜底必须排在它之前，原页规则才优先。
    const packagedIndex = styles.findIndex((node) => node.getAttribute('data-fullfold-snapshot') === '1');
    expect(fallbackIndex).toBeGreaterThanOrEqual(0);
    expect(packagedIndex).toBeGreaterThan(fallbackIndex);
    expect(styles[fallbackIndex].textContent).toContain('#read-article-holder');
    // 专栏/动态是浅色站点，兜底不能跟随系统深色切 body。
    expect(styles[fallbackIndex].textContent).not.toContain('prefers-color-scheme');
  });
});

describe('M2 配图后加载也触发重切片', () => {
  it('正文长度不变、补出配图时 captureSlice 会再次调用', async () => {
    const doc = loadPage(`<!doctype html><html><head><title>补图</title></head><body>
      <main id="tl">${tweetMarkup({ id: '100', text: '正文长度不变' })}</main>
      </body></html>`);
    const timeline = doc.querySelector('#tl') as HTMLElement;
    let scrolled = false;
    let y = 0;
    const env = {
      scrollY: () => y,
      scrollTo: (next: number) => {
        y = next;
        if (!scrolled && next > 0) {
          scrolled = true;
          timeline.innerHTML = tweetMarkup({
            id: '100',
            text: '正文长度不变',
            extra: '<div data-testid="tweetPhoto"><img src="https://pbs.twimg.com/media/Late?format=jpg&amp;name=small"></div>',
          });
        }
      },
      viewportHeight: () => 800,
      sleep: async () => undefined,
    };
    const seen: Array<{ key: string; images: number }> = [];
    await collectXThreadLive(doc, X_URL, env, {
      expandThread: true,
      captureSlice: (element) => {
        const slice = captureXTweetSlice(element, X_URL);
        if (!slice) return null;
        seen.push({ key: slice.key, images: slice.images });
        return { key: slice.key, chars: slice.chars, images: slice.images, quote: slice.quote };
      },
    });
    const key = xTweetKey({
      id: '100',
      displayName: 'alice',
      handle: 'alice',
      publishedAt: '2026-12-06T09:00:00Z',
      text: '正文长度不变',
      images: [],
      quote: null,
      card: null,
    });
    const calls = seen.filter((item) => item.key === key);
    expect(calls.length).toBeGreaterThanOrEqual(2);
    expect(calls.some((item) => item.images === 1)).toBe(true);
  });
});

describe('M3 静态切片上限 / 子推文视频回跳 / 残余视频封面', () => {
  it('不滚动路径也按 30 条截断，与 Markdown 对齐', async () => {
    const tweets = Array.from({ length: 35 }, (_, index) =>
      tweetMarkup({ id: String(index + 1), text: `第 ${index + 1} 条正文` }),
    ).join('');
    const doc = loadPage(`<!doctype html><html><head><title>长串</title></head><body><main>${tweets}</main></body></html>`);
    const page = await extractArticleFromLiveDocumentAsync(doc, fakeXWindow(X_URL), {
      expandThread: false,
    });
    expect(page.ok).toBe(true);
    if (!page.ok) return;
    const html = page.article.snapshotHtml ?? '';
    expect((html.match(/data-fullfold-tweet-index="/g) ?? []).length).toBe(30);
    expect(html).toContain('第 1 条正文');
    expect(html).toContain('第 30 条正文');
    expect(html).not.toContain('第 31 条正文');
    expect(page.article.title).toContain('第 1 条正文');
    expect(parse(html).querySelector('title')?.textContent).toContain('第 1 条正文');
  });

  it('子推文的视频回跳指向该推文自身，残余 video poster 也升级 orig', () => {
    const doc = loadPage(`<!doctype html><html><head><title>X</title></head><body>
      ${tweetMarkup({
        id: '2',
        text: '第二条带视频',
        extra:
          '<video poster="https://pbs.twimg.com/media/Poster2?format=jpg&amp;name=small"><source src="blob:https://x.com/x"></video>',
      })}
      </body></html>`);
    const article = doc.querySelector('article') as Element;
    const slice = captureXTweetSlice(article, X_URL);
    expect(slice).not.toBeNull();
    expect(slice!.html).not.toContain('<video');
    expect(slice!.html).toContain('https://x.com/alice/status/2');
    expect(slice!.html).toContain('name=orig');
    expect(slice!.html).not.toContain('name=small');
  });
});

describe('M4 链接绝对化 / 话题 id / B 站信息卡与噪音', () => {
  it('小红书正文链接绝对化，多个话题不再重复 id', () => {
    const doc = loadPage(`<!doctype html><html><head><title>链接</title></head><body>
      <div id="noteContainer"><div class="note-container">
        <div class="media-container"><img src="https://sns-webpic-qc.xhscdn.com/a.jpg"></div>
        <h1 id="detail-title">标题</h1>
        <div id="detail-desc"><a href="/search?q=露营">站内搜索</a></div>
      </div></div></body></html>`);
    const snapshot = buildXhsSnapshotDocument(doc, XHS_URL, {
      noteId: XHS_NOTE_ID,
      title: '标题',
      desc: '正文',
      author: '阿岚',
      publishedAt: null,
      tags: ['露营', '徒步'],
      images: ['https://sns-webpic-qc.xhscdn.com/a.jpg'],
      isVideo: false,
    });
    expect(snapshot).not.toBeNull();
    const parsed = parse(snapshot!.html);
    const expected = new URL('/search?q=%E9%9C%B2%E8%90%A5', XHS_URL).href;
    expect(parsed.querySelector(`a[href="${expected}"]`)).not.toBeNull();
    expect(parsed.querySelectorAll('#hash-tag')).toHaveLength(0);
    expect(parsed.body.textContent).toContain('露营');
    expect(parsed.body.textContent).toContain('徒步');
  });

  it('B 站专栏正文相对链接绝对化，内嵌视频换封面卡', () => {
    const doc = loadPage(`<!doctype html><html><head><base href="https://www.bilibili.com/read/cv123"><title>专栏</title></head><body>
      <div class="article-container"><h1>标题</h1><div id="read-article-holder">
        <p>正文 <a href="/read/cv999">相关阅读</a></p>
        <video poster="//i0.hdslb.com/bfs/article/poster.jpg"><source src="https://upos.example/video.m4s"></video>
      </div></div></body></html>`);
    const result = renderBiliArticle(doc, 'https://www.bilibili.com/read/cv123', 'column', null, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('https://www.bilibili.com/read/cv999');
    expect(html).not.toContain('<video');
    expect(html).toContain('https://i0.hdslb.com/bfs/article/poster.jpg');
    expect(html).toContain('内嵌视频为在线播放');
    expect(result.article.inlineImages).toContain('https://i0.hdslb.com/bfs/article/poster.jpg');
  });

  it('B 站视频卡 UP 主/时间只出现一次，补齐联合投稿作者', () => {
    const doc = loadPage('<!!doctype html><html><head><title>视频</title></head><body><div class="video-info-container"></div></body></html>');
    const state = {
      bvid: 'BV1xx411c7mD',
      videoData: {
        title: '联合投稿视频',
        pic: '//i0.hdslb.com/bfs/archive/cover.jpg',
        owner: { name: '主 UP' },
        staff: [{ name: '主 UP' }, { name: '协作 UP' }],
        duration: 372,
        pubdate: 1735689600,
        desc: '简介',
        pages: [],
      },
      tags: [],
    };
    const result = renderBiliArticle(doc, 'https://www.bilibili.com/video/BV1xx411c7mD', 'video', state, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const parsed = parse(result.article.snapshotHtml ?? '');
    const text = parsed.querySelector('.fullfold-snapshot__body')?.textContent ?? '';
    expect(text.match(/UP 主/g) ?? []).toHaveLength(1);
    expect(text).toContain('主 UP、协作 UP');
    expect(text.match(/发布于/g) ?? []).toHaveLength(1);
    expect(text.match(/原视频/g) ?? []).toHaveLength(1);
  });

  it('B 站动态新增噪音选择器全部剔除', () => {
    const doc = loadPage(`<!doctype html><html><head><title>动态</title></head><body>
      <div class="bili-dyn-list"><div class="bili-dyn-list__item">
        <div class="bili-dyn-item__main"><div class="bili-rich-text"><p>当前动态正文</p></div></div>
        <div class="bili-dyn-item__footer">动态底部操作</div>
      </div></div>
      <div class="bili-dyn-up-list">推荐 UP 列表</div>
      <div class="bili-dyn-my-info">我的信息</div>
      <div class="bili-dyn-topic-panel">话题面板</div>
      <div class="side-toolbar">侧边工具条</div>
      <div class="bili-opus-view__right">右侧栏</div>
      <div class="unlogin-popover">登录提示</div>
      <bili-comments>评论</bili-comments>
      </body></html>`);
    const result = renderBiliArticle(doc, 'https://t.bilibili.com/123456', 'opus', null, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const html = result.article.snapshotHtml ?? '';
    expect(html).toContain('当前动态正文');
    for (const word of ['动态底部操作', '推荐 UP 列表', '我的信息', '话题面板', '侧边工具条', '右侧栏', '登录提示', '评论']) {
      expect(html).not.toContain(word);
    }
  });

  it('cleanBiliImage 拒绝 data: 等非 http(s) 协议', () => {
    expect(cleanBiliImage('data:image/png;base64,AAAA')).toBe('');
    expect(cleanBiliImage('javascript:alert(1)')).toBe('');
    expect(cleanBiliImage('//i0.hdslb.com/bfs/archive/a.jpg@100w.webp')).toBe(
      'https://i0.hdslb.com/bfs/archive/a.jpg',
    );
  });
});
