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
import { inlineButtonLabel, inlineButtonTextLabel } from '../src/lib/inlineClip';

const VIDEO_URL = 'https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333.999';
const BANGUMI_URL = 'https://www.bilibili.com/bangumi/play/ep123456';

describe('哔哩哔哩档位 A', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('视频页被精准接管，番剧页仍回退通用提取', () => {
    expect(biliPageKind(VIDEO_URL)).toBe('video');
    expect(biliPageKind(BANGUMI_URL)).toBeNull();
    expect(bilibiliSiteAdapter.matchUrl(VIDEO_URL)).toBe(true);
    expect(bilibiliSiteAdapter.matchUrl(BANGUMI_URL)).toBe(false);
    expect(bilibiliSiteAdapter.probe(document, VIDEO_URL)?.pageKind).toBe('video');
    expect(findAdapter(VIDEO_URL)?.id).toBe('bilibili');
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
    expect(result.article.authorAvatarUrl).toBe('https://i0.hdslb.com/bfs/face/member/noface.jpg');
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

describe('B 站视频页（/video/BV*）', () => {
  const VIDEO_STATE = {
    videoData: {
      bvid: 'BV1xx411c7mD',
      title: '真正的视频标题',
      pic: 'https://i0.hdslb.com/bfs/archive/cover.jpg@1280w_720h.webp',
      desc: '视频简介第一段。',
      pubdate: 1794706813,
      duration: 754,
      dimension: { width: 1920, height: 1080, rotate: 0 },
      owner: { mid: 1, name: '示例UP主' },
    },
  };

  it('主世界 videoData：标题、UP 主、简介、高清封面与尺寸齐全，正文原位输出 <video>', () => {
    document.body.innerHTML = '<div id="app"></div>';
    const result = renderBiliArticle(document, VIDEO_URL, 'video', { video: VIDEO_STATE.videoData });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('真正的视频标题');
    expect(article.author).toBe('示例UP主');
    expect(article.published_at).toBe('2026-11-15');
    expect(article.cover).toBe('https://i0.hdslb.com/bfs/archive/cover.jpg');
    expect(article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://i0.hdslb.com/bfs/archive/cover.jpg"></video>',
    );
    expect(article.markdown).toContain('视频简介第一段。');
    expect(article.videos).toEqual([
      expect.objectContaining({
        id: 'v1',
        pageUrl: 'https://www.bilibili.com/video/BV1xx411c7mD',
        platform: 'bilibili',
        poster: 'https://i0.hdslb.com/bfs/archive/cover.jpg',
        durationMs: 754000,
        width: 1920,
        height: 1080,
      }),
    ]);
    // 快照里的播放器换成封面卡，绝不留黑块或播放器壳。
    expect(article.snapshotHtml ?? '').not.toContain('<video');
  });

  it('主世界缺失时退回活 DOM 与 og:image，不落入通用 Defuddle', () => {
    document.head.innerHTML =
      '<meta property="og:image" content="https://i0.hdslb.com/bfs/archive/fallback.jpg"><title>视频页</title>';
    document.body.innerHTML = `
      <h1 class="video-title">DOM 标题</h1>
      <div class="up-info--name">DOM UP 主</div>
      <div class="desc-info-text">DOM 简介</div>`;
    const result = renderBiliArticle(document, VIDEO_URL, 'video', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('DOM 标题');
    expect(result.article.author).toBe('DOM UP 主');
    expect(result.article.markdown).toContain('DOM 简介');
    expect(result.article.markdown).toContain('fallback.jpg');
  });

  it('readMainWorldState 只回传 videoData 的纯字段', () => {
    const win = window as unknown as Record<string, unknown>;
    win.__INITIAL_STATE__ = { videoData: { ...VIDEO_STATE.videoData, pages: [{ cid: 1 }] }, huge: { a: 1 } };
    try {
      const state = readMainWorldState('bilibili');
      const video = state?.video as Record<string, unknown>;
      expect(video).toMatchObject({
        bvid: 'BV1xx411c7mD',
        title: '真正的视频标题',
        author: '示例UP主',
        duration: 754,
        width: 1920,
        height: 1080,
      });
      expect(video).not.toHaveProperty('pages');
    } finally {
      delete win.__INITIAL_STATE__;
    }
  });

  it('SPA 已切到新视频但主世界仍是旧 videoData：bvid 不一致就丢弃旧数据，退回活 DOM', () => {
    document.head.innerHTML = '<title>新视频页</title>';
    document.body.innerHTML = `
      <h1 class="video-title">新视频标题</h1>
      <div class="up-info--name">新 UP 主</div>
      <div class="desc-info-text">新视频简介</div>`;
    const result = renderBiliArticle(
      document,
      'https://www.bilibili.com/video/BV1NEW000001',
      'video',
      { video: VIDEO_STATE.videoData },
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    // 旧代码会直接用上一条视频的标题/UP 主/封面，剪藏内容整体错位。
    expect(result.article.title).toBe('新视频标题');
    expect(result.article.author).toBe('新 UP 主');
    expect(result.article.videos?.[0]?.pageUrl).toBe(
      'https://www.bilibili.com/video/BV1NEW000001',
    );
  });
});

describe('B 站 opus 正文范围（真页回归）', () => {
  const URL = 'https://www.bilibili.com/opus/999999';
  const HTML = `<!doctype html><html><head><title>示例 opus 标题 - 哔哩哔哩</title></head><body>
    <div class="opus-detail">
      <div class="bili-opus-view">
        <div class="opus-module-top"><div class="opus-module-top__album__cover">
          <img src="//i0.hdslb.com/bfs/new_dyn/cover.jpg@1416w">
        </div></div>
        <div class="opus-module-title"><span class="opus-module-title__text">示例 opus 标题</span></div>
        <div class="opus-module-author">
          <div class="opus-module-author__avatar"><img src="//i0.hdslb.com/bfs/face/author.jpg"></div>
          <div class="opus-module-author__name">alice</div>
          <div class="opus-module-author__pub__text">2026年12月06日 12:00</div>
        </div>
        <div class="opus-module-topic">示例话题</div>
        <div class="opus-module-content">
          <p>第一段正文。</p>
          <div class="opus-para-pic"><img src="//i0.hdslb.com/bfs/new_dyn/body.jpg@1192w"></div>
        </div>
        <div class="opus-module-copyright">本文为我原创，未经授权禁止转载</div>
      </div>
      <div class="bili-popup"><div class="coin-popup"><img src="//i0.hdslb.com/bfs/static/coin-ani.png"></div></div>
      <div class="bpx-player-container"><div class="bpx-player-error-sign">
        <img src="//i0.hdslb.com/bfs/activity-plat/err.png">
      </div></div>
    </div></body></html>`;

  it('opus 正文只取 .opus-module-content，标题/版权条隔离且作者与话题归位', () => {
    document.body.innerHTML = HTML;
    const images = articleImages(document, 'opus');
    expect(images).toEqual(['https://i0.hdslb.com/bfs/new_dyn/body.jpg']);
    const result = renderBiliArticle(document, URL, 'opus', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('第一段正文');
    expect(md).toContain('https://i0.hdslb.com/bfs/new_dyn/body.jpg');
    // v0.1.9：作者/日期轻元信息与文末 #话题 落入正文 Markdown，不计入侧栏标签。
    expect(md).toContain('作者：alice');
    expect(md).toContain('发布：2026-12-06');
    expect(md.trimEnd().endsWith('#示例话题')).toBe(true);
    expect(md).not.toContain('示例 opus 标题');
    expect(md).not.toContain('本文为我原创');
    expect(md).not.toContain('cover.jpg');
  });
});

describe('B 站分 P 地址规范化（审计 #17）', () => {
  beforeEach(() => {
    document.body.innerHTML = `
      <h1 class="video-title">分 P 示例视频</h1>
      <meta property="og:image" content="https://i0.hdslb.com/bfs/archive/poster.jpg">
      <div class="desc-info-text">分 P 简介</div>`;
  });

  it('视频页保留合法 p 分 P 参数并剥离追踪参数与 hash', () => {
    const url = 'https://www.bilibili.com/video/BV1xx411c7mD?p=2&spm_id_from=333.999&vd_source=abc#reply';
    const result = renderBiliArticle(document, url, 'video', null);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/video/BV1xx411c7mD?p=2');
    expect(result.article.videos?.[0]?.pageUrl).toBe('https://www.bilibili.com/video/BV1xx411c7mD?p=2');
    expect(result.article.sourceUrl).not.toContain('spm_id_from');
    expect(result.article.sourceUrl).not.toContain('vd_source');
  });

  it('非法 p（0 / 非数字）不保留，避免不同地址互相碰撞', () => {
    for (const bad of ['p=0', 'p=abc', 'p=-1']) {
      const result = renderBiliArticle(
        document,
        `https://www.bilibili.com/video/BV1xx411c7mD?${bad}&spm_id_from=333.999`,
        'video',
        null,
      );
      expect(result.ok).toBe(true);
      if (!result.ok) continue;
      expect(result.article.sourceUrl).toBe('https://www.bilibili.com/video/BV1xx411c7mD');
      expect(result.article.videos?.[0]?.pageUrl).toBe('https://www.bilibili.com/video/BV1xx411c7mD');
    }
  });
});

describe('B 站视频登记状态与快照封面去重回归', () => {
  const VIDEO_URL = 'https://www.bilibili.com/video/BV1pgUrztETz/';
  const VIDEO_STATE = {
    videoData: {
      bvid: 'BV1pgUrztETz',
      title: '根本没有这样的复联😭【复联5平行宇宙】',
      pic: 'https://i1.hdslb.com/bfs/archive/fca0c3ce.jpg@1280w_720h.webp',
      desc: '比原片好看系列',
      pubdate: 1797921862,
      duration: 158,
      dimension: { width: 1920, height: 1080, rotate: 0 },
      owner: { mid: 1, name: '茶咩cc' },
    },
  };

  it('视频页只登记元数据与封面：不虚构媒体直链，快照剔除隐藏分享图', () => {
    document.body.innerHTML = `
      <div id="app">
        <img id="wxwork-share-pic" src="//i1.hdslb.com/bfs/archive/fca0c3ce-share.jpg@1280w_720h.webp">
        <div class="video-info-title"><h1 class="video-title">根本没有这样的复联😭【复联5平行宇宙】</h1></div>
        <div class="up-name">茶咩cc</div>
        <div class="desc-info-text">比原片好看系列</div>
        <div class="video-share-popover">
          <div class="video-capture">
            <img class="video-capture-img" src="//i1.hdslb.com/bfs/archive/fca0c3ce-share.jpg@1280w_720h.webp">
          </div>
        </div>
        <div class="video-toolbar-left"><span>12.3万</span></div>
      </div>`;
    const result = renderBiliArticle(document, VIDEO_URL, 'video', { video: VIDEO_STATE.videoData });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('根本没有这样的复联😭【复联5平行宇宙】');
    expect(article.author).toBe('茶咩cc');
    expect(article.published_at).toBe('2026-12-22');
    expect(article.cover).toBe('https://i1.hdslb.com/bfs/archive/fca0c3ce.jpg');
    // 登记型视频：只有封面与元数据，正文原位标签无媒体直链。
    expect(article.videos).toHaveLength(1);
    expect(article.videos?.[0]).toMatchObject({
      id: 'v1',
      pageUrl: VIDEO_URL,
      platform: 'bilibili',
      poster: 'https://i1.hdslb.com/bfs/archive/fca0c3ce.jpg',
      durationMs: 158_000,
    });
    expect(article.videos?.[0]?.mediaUrl).toBeUndefined();
    expect(article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://i1.hdslb.com/bfs/archive/fca0c3ce.jpg"></video>',
    );
    // 隐藏分享图与分享浮层不再进快照，也不再进配图下载清单。
    const html = article.snapshotHtml ?? '';
    expect(html).not.toContain('fca0c3ce-share.jpg');
    expect(html).not.toContain('wxwork-share-pic');
    expect(html).not.toContain('video-share-popover');
    expect(article.inlineImages.some((url) => url.includes('fca0c3ce-share.jpg'))).toBe(false);
  });

  it('B 站页内按钮已保存态文案明确是「已登记」而非已下载视频', () => {
    expect(inlineButtonLabel('bilibili', 'bili-video', 'saved')).toBe('已登记到 Fullfold');
    expect(inlineButtonTextLabel('saved', 'bili-action')).toBe('已登记');
    expect(inlineButtonLabel('unsplash', 'unsplash-photo', 'saved')).toBe('已保存到 Fullfold');
    expect(inlineButtonTextLabel('saved', 'detail')).toBe('已保存');
  });
});
