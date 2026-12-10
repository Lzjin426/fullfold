// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  articleImages,
  biliPageKind,
  biliPublishedAt,
  biliVideoId,
  cleanBiliImage,
  formatClock,
  parseClock,
  renderBiliArticle,
} from '../src/lib/sites/bilibili';
import { bilibiliSiteAdapter } from '../src/lib/sites/bilibili';
import { readMainWorldState } from '../src/lib/sites/mainWorld';

const VIDEO_URL = 'https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333.999';

function videoState(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    bvid: 'BV1xx411c7mD',
    currentTime: 323,
    videoData: {
      title: '一次认真的相机对比',
      pic: '//i0.hdslb.com/bfs/archive/cover.jpg@672w_378h_1c.webp',
      owner: { name: '影视飓风' },
      staff: [{ name: '联合投稿人' }],
      pubdate: 1762900000,
      duration: 1122,
      desc: '00:00 开箱\n05:23 核心测试\n11:40 总结',
      pages: [
        { page: 1, part: '开箱', duration: 300 },
        { page: 2, part: '测试', duration: 822 },
      ],
      ...overrides,
    },
    tags: [{ tag_name: '数码' }, { tag_name: '评测' }],
  };
}

describe('哔哩哔哩档位 A', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });
  it('视频页生成高质感卡片：封面/UP/时长/简介/分P/章节/标签与回跳', () => {
    const result = renderBiliArticle(document, VIDEO_URL, 'video', videoState(), true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(result.article.html).toBe('');
    expect(result.article.cover).toBe('https://i0.hdslb.com/bfs/archive/cover.jpg');
    expect(md).toContain('UP 主：影视飓风、联合投稿人');
    expect(md).toContain('时长 18:42');
    expect(md).toContain('## 视频简介');
    expect(md).toContain('## 分 P 目录');
    expect(md).toContain('## 章节目录');
    expect(md).toContain('?t=323');
    expect(md).toContain('`#数码`');
    expect(md).not.toContain('评论');
    expect(result.article.author).toContain('影视飓风');
  });

  it('?p=2 保留分集参数，分 P 目录不从带 ?p 的地址二次拼接', () => {
    const result = renderBiliArticle(
      document,
      `${VIDEO_URL}&p=2`,
      'video',
      videoState(),
      true,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/video/BV1xx411c7mD?p=2');
    expect(md).toContain('?p=2&t=323');
    expect(md).toContain('[P2 · 测试（13:42）](https://www.bilibili.com/video/BV1xx411c7mD?p=2)');
    expect(md).not.toContain('?p=2?p=');
    expect(biliVideoId('https://www.bilibili.com/list/1?bvid=BV1xx411c7mD')).toBe(
      'BV1xx411c7mD',
    );
  });

  it('bvid 不匹配时安全降级活 DOM，不串上一个视频', () => {
    document.body.innerHTML = `
      <h1 class="video-title">当前视频标题</h1>
      <div class="up-name">当前 UP</div>
      <div class="basic-desc-info">当前简介</div>
      <meta property="og:image" content="//i0.hdslb.com/bfs/archive/current.jpg@100w.webp">`;
    const result = renderBiliArticle(
      document,
      VIDEO_URL,
      'video',
      { ...videoState({ title: '上一个视频' }), bvid: 'BVother' },
      false,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('当前视频标题');
    expect(result.article.markdown).not.toContain('上一个视频');
    expect(result.article.markdown).not.toContain('?t=');
  });

  it('播放时间依次从主世界、video、控制栏文本读取', () => {
    document.body.innerHTML = `<h1 class="video-title">标题</h1><div class="bpx-player-ctrl-time-current">05:23</div>`;
    const fromDomLabel = renderBiliArticle(document, VIDEO_URL, 'video', null, true);
    expect(fromDomLabel.ok && fromDomLabel.article.markdown).toContain('?t=323');

    document.body.innerHTML = '<h1 class="video-title">标题</h1><video></video>';
    const video = document.querySelector('video') as HTMLVideoElement;
    Object.defineProperty(video, 'currentTime', { value: 323, configurable: true });
    const fromVideo = renderBiliArticle(document, VIDEO_URL, 'video', null, true);
    expect(fromVideo.ok && fromVideo.article.markdown).toContain('05:23 继续观看');
    expect(parseClock('05:23')).toBe(323);
    expect(formatClock(1122)).toBe('18:42');
  });

  it('关闭时间点开关时不生成秒数，番剧链接保持 ep 规范地址', () => {
    const result = renderBiliArticle(document, VIDEO_URL, 'video', videoState(), false);
    expect(result.ok && result.article.markdown).not.toContain('继续观看');
    const bangumi = renderBiliArticle(
      document,
      'https://www.bilibili.com/bangumi/play/ep123456',
      'bangumi',
      { epId: '123456', mediaInfo: { title: '纪录片', evaluate: '简介' }, epInfo: { long_title: '第一集', cover: '//i0.hdslb.com/ep.jpg' } },
      true,
    );
    expect(bangumi.ok && bangumi.article.markdown).toContain('/bangumi/play/ep123456');
    expect(cleanBiliImage('//i0.hdslb.com/a.jpg@100w_100h.webp')).toBe('https://i0.hdslb.com/a.jpg');
  });

  it('番剧当前进度优先取主世界 currentTime', () => {
    const result = renderBiliArticle(
      document,
      'https://www.bilibili.com/bangumi/play/ep123456#reply',
      'bangumi',
      {
        epId: '123456',
        currentTime: 88,
        mediaInfo: { title: '纪录片', evaluate: '简介' },
        epInfo: { id: 123456, long_title: '第一集', cover: '//i0.hdslb.com/ep.jpg' },
      },
      true,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('?t=88');
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/bangumi/play/ep123456');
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
    const result = renderBiliArticle(document, 'https://www.bilibili.com/opus/123#reply', 'opus', null, true);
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
    const result = renderBiliArticle(document, 'https://t.bilibili.com/123', 'opus', null, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('老动态第一行');
    expect(result.article.markdown).toContain('老动态第二行');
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
    const result = renderBiliArticle(document, 'https://www.bilibili.com/read/cv123', 'column', null, true);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.html).toBe('');
    expect(result.article.markdown).toContain('第一段正文');
    expect(result.article.markdown).toContain('https://i0.hdslb.com/bfs/article/a.jpg');
    expect(result.article.markdown).not.toContain('评论内容');
    expect(result.article.sourceUrl).toBe('https://www.bilibili.com/read/cv123');
    expect(biliPageKind('https://t.bilibili.com/123')).toBe('opus');
    expect(biliPageKind('https://www.bilibili.com/opus/123')).toBe('opus');
    expect(bilibiliSiteAdapter.probe(document, VIDEO_URL, videoState())?.mediaTimestampSec).toBe(323);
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
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null, true);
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
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null, true);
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
    const result = renderBiliArticle(document, OPUS_URL, 'opus', null, true);
    expect(result.ok && result.article.published_at).toBe('2026-11-15');
    expect(biliPublishedAt(document)).toBe('2026-11-15');
  });

  it('页面没有日期文本时用主世界 pub_ts 兜底，并开启主世界采样', () => {
    document.body.innerHTML =
      '<div class="opus-detail"><div class="opus-module-content"><p>只有正文</p></div></div>';
    expect(bilibiliSiteAdapter.needsMainWorldState?.(OPUS_URL)).toBe(true);
    const result = renderBiliArticle(document, OPUS_URL, 'opus', { opusPubTs: 1794706813 }, true);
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
