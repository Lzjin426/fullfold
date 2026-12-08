// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  biliPageKind,
  biliVideoId,
  cleanBiliImage,
  formatClock,
  parseClock,
  renderBiliArticle,
} from '../src/lib/sites/bilibili';
import { bilibiliSiteAdapter } from '../src/lib/sites/bilibili';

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
