// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';
import {
  noteFromMainWorld,
  parseXhsNote,
  upgradeXiaohongshuImageUrl,
  xhsNoteId,
  xiaohongshuSiteAdapter,
} from '../src/lib/sites/xiaohongshu';
import { buildExtractedArticlePayload, sourceFromPage } from '../src/lib/payload';
import { cleanXhsUrl, scrubXhsUrlAttributes, scrubXhsUrlText, xhsPrivateOpenUrl } from '../src/lib/sites/xhsUrl';

const NOTE_ID = '64f1a2b3c4d5e6f708091a2b';
const URL = `https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=abc`;

function noteState(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    noteId: NOTE_ID,
    entry: {
      title: '周末去山里',
      desc: '第一段\n#露营[话题]# 很好玩',
      user: { nickname: '阿岚' },
      time: 1725600000000,
      tagList: [{ name: '露营' }, { name: '徒步' }],
      imageList: [
        { urlDefault: 'http://sns-webpic-qc.xhscdn.com/a.jpg' },
        {
          infoList: [
            { imageScene: 'WB_PRV', url: 'https://sns-webpic-qc.xhscdn.com/low.jpg' },
            { imageScene: 'WB_DFT', url: 'https://sns-webpic-qc.xhscdn.com/high.jpg!nd_dft_wlteh_webp_3' },
          ],
        },
      ],
      ...overrides,
    },
  };
}

describe('小红书适配', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });
  it('主世界状态命中且 ID 匹配：一次拿齐未滑动轮播图与结构化文本', () => {
    const note = noteFromMainWorld(URL, noteState());
    expect(note?.images).toEqual([
      'https://sns-webpic-qc.xhscdn.com/a.jpg',
      'https://sns-webpic-qc.xhscdn.com/high.jpg!nd_dft_wlteh_webp_3',
    ]);
    expect(note?.title).toBe('周末去山里');
    expect(note?.author).toBe('阿岚');
    expect(note?.publishedAt).toBe('2024-09-06');
    expect(note?.tags).toEqual(['露营', '徒步']);
    expect(note?.desc).toBe('第一段\n很好玩');
    expect(note?.desc).not.toContain('[话题]#');
    expect(note?.desc).not.toContain('#露营');
  });

  it('SPA noteId 不匹配时安全降级活 DOM，绝不串上一篇笔记', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">当前笔记</div>
        <div id="detail-desc"><span class="note-text">当前正文</span></div>
        <div class="author-wrapper"><span class="username">当前作者</span></div>
        <div class="swiper-slide"><img src="https://sns-webpic-qc.xhscdn.com/current.jpg"></div>
      </div>
      <div id="note-comments"><img src="https://sns-webpic-qc.xhscdn.com/comment.jpg"></div>`;
    const stale = { ...noteState({ title: '上一篇', imageList: [] }), noteId: 'ffffffffffffffffffffffff' };
    const note = parseXhsNote(document, URL, stale);
    expect(note?.title).toBe('当前笔记');
    expect(note?.author).toBe('当前作者');
    expect(note?.images).toEqual(['https://sns-webpic-qc.xhscdn.com/current.jpg']);
    expect(note?.desc).not.toContain('上一篇');
  });

  it('评论区与推荐流彻底隔离，列表页/登录墙给中文提示', async () => {
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">正文</div>
        <div class="swiper-slide"><img src="https://sns-webpic-qc.xhscdn.com/ok.jpg"></div>
      </div>
      <div id="note-comments"><img src="https://sns-webpic-qc.xhscdn.com/bad.jpg"></div>
      <div class="feeds-container"><img src="https://sns-webpic-qc.xhscdn.com/feed.jpg"></div>`;
    const collected = await xiaohongshuSiteAdapter.collectImages?.(document, window, URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual([
      'https://sns-webpic-qc.xhscdn.com/ok.jpg',
    ]);

    const list = xiaohongshuSiteAdapter.probe(document, 'https://www.xiaohongshu.com/explore');
    expect(list?.description).toContain('点开具体笔记');
    document.body.innerHTML = '';
    const empty = await xiaohongshuSiteAdapter.extractArticle(
      document,
      window,
      `https://www.xiaohongshu.com/explore/${'f'.repeat(24)}`,
      {},
    );
    expect(empty.ok).toBe(false);
  });

  it('复制 slide 不会插到封面之前，并按 slide 索引保序', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container">
          <div class="swiper-slide swiper-slide-duplicate" data-swiper-slide-index="0">
            <img src="https://sns-webpic-qc.xhscdn.com/duplicate.jpg">
          </div>
          <div class="swiper-slide" data-swiper-slide-index="1">
            <img src="https://sns-webpic-qc.xhscdn.com/second.jpg">
          </div>
          <div class="swiper-slide" data-swiper-slide-index="0">
            <img src="https://sns-webpic-qc.xhscdn.com/first.jpg">
          </div>
        </div>
      </div>`;
    const note = parseXhsNote(document, URL, null);
    expect(note?.images).toEqual([
      'https://sns-webpic-qc.xhscdn.com/first.jpg',
      'https://sns-webpic-qc.xhscdn.com/second.jpg',
    ]);
    expect(upgradeXiaohongshuImageUrl('//sns-webpic-qc.xhscdn.com/a.jpg')).toBe(
      'https://sns-webpic-qc.xhscdn.com/a.jpg',
    );
  });

  it('正文、作者、日期、标签都不读取评论区与推荐流', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">主标题</div>
        <div id="detail-desc"><span class="note-text">主正文</span></div>
        <div class="author-wrapper"><span class="username">主作者</span></div>
        <div class="bottom-container"><span class="date">2024-09-06</span></div>
        <a id="hash-tag" class="tag" href="/search?q=露营">#露营</a>
        <div id="note-comments">
          <div class="comment-item">
            <div class="title">评论标题</div>
            <div class="desc">评论正文</div>
            <span class="username">评论作者</span>
            <span class="date">2025-01-01</span>
            <a class="tag" href="/x">#评论标签</a>
          </div>
        </div>
        <div class="feeds-container"><div class="title">推荐标题</div></div>
      </div>`;
    const note = parseXhsNote(document, URL, null);
    expect(note?.title).toBe('主标题');
    expect(note?.desc).toBe('主正文');
    expect(note?.author).toBe('主作者');
    expect(note?.publishedAt).toBe('2024-09-06');
    expect(note?.tags).toEqual(['露营']);
  });

  it('图文笔记输出正文 + 轮播图 + 话题，html 为空', async () => {
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState(),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.html).toBe('');
    expect(result.article.cover).toContain('xhscdn.com');
    expect(result.article.markdown).toContain('#露营');
    expect(result.article.inlineImages).toHaveLength(2);
    expect(xhsNoteId('https://www.xiaohongshu.com/user/profile/u1/' + NOTE_ID)).toBe(NOTE_ID);
  });

  it('视频笔记：原位输出 <video> 标签，封面不再冒充轮播图', async () => {
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        type: 'video',
        desc: '文案仍然保留',
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/video-cover.jpg' }],
        video: {
          media: {
            stream: {
              h264: [{ masterUrl: 'https://sns-video.xhscdn.com/stream/master.mp4', duration: 12 }],
            },
          },
          capa: { duration: 12 },
        },
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('文案仍然保留');
    expect(result.article.markdown).toContain('#露营');
    expect(result.article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://sns-webpic-qc.xhscdn.com/video-cover.jpg"></video>',
    );
    expect(result.article.markdown).not.toContain('![](https://sns-webpic-qc.xhscdn.com/video-cover.jpg)');
    expect(result.article.markdown).not.toContain('这是一篇视频笔记');
    expect(result.article.cover).toContain('video-cover.jpg');
    expect(result.article.inlineImages).toEqual([
      'https://sns-webpic-qc.xhscdn.com/video-cover.jpg',
    ]);
    expect(result.article.videos?.[0]?.mediaUrl).toBe('https://sns-video.xhscdn.com/stream/master.mp4');
    expect(result.article.videos?.[0]?.durationMs).toBe(12000);
    expect(result.article.snapshotHtml ?? '').toContain('data-fullfold-video="1"');
    expect(result.article.snapshotHtml ?? '').not.toContain('<video');
  });
});

describe('小红书视频笔记主世界字段', () => {
  it('主世界精简 video（masterUrl / 时长 / 宽高）直接进入 ExtractedVideo', () => {
    const note = noteFromMainWorld(URL, {
      noteId: NOTE_ID,
      entry: {
        title: '视频笔记',
        desc: '正文',
        type: 'video',
        user: { nickname: '阿岚' },
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/cover.jpg' }],
      },
      video: {
        masterUrl: 'https://sns-video.xhscdn.com/stream/master-h264.mp4',
        duration: 18,
        width: 1080,
        height: 1920,
      },
    });
    expect(note?.isVideo).toBe(true);
    expect(note?.video).toEqual({
      mediaUrl: 'https://sns-video.xhscdn.com/stream/master-h264.mp4',
      poster: 'https://sns-webpic-qc.xhscdn.com/cover.jpg',
      durationMs: 18000,
      width: 1080,
      height: 1920,
    });
    // 视频封面不再作为普通轮播图。
    expect(note?.images).toEqual([]);
  });
});

describe('小红书真实缺陷回归（去隐私合成）', () => {
  it('主世界头像与作者区头像都能提取，缺省时不虚构', () => {
    const withWorld = noteFromMainWorld(URL, noteState({ user: { nickname: '阿岚', avatar: 'https://sns-avatar-qc.xhscdn.com/avatar/a.jpg' } }));
    expect(withWorld?.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/a.jpg');
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">标题</div>
        <div id="detail-desc"><span class="note-text">正文</span></div>
        <div class="author-wrapper">
          <img src="https://sns-avatar-qc.xhscdn.com/avatar/dom.jpg" alt="">
          <span class="username">阿岚</span>
        </div>
        <div class="swiper-slide"><img src="https://sns-webpic-qc.xhscdn.com/pic.jpg"></div>
      </div>`;
    const domNote = parseXhsNote(document, URL, null);
    expect(domNote?.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/dom.jpg');
  });

  it('头像 URL 只清洗小尺寸/水印处理段并保留签名参数，详情主世界与 DOM 作者区输出一致', () => {
    const rawAvatar =
      'https://sns-avatar-qc.xhscdn.com/avatar/hd.jpg?imageMogr2/thumbnail/!100x100r&sign=keep';
    const withWorld = noteFromMainWorld(
      URL,
      noteState({ user: { nickname: '阿岚', avatar: rawAvatar } }),
    );
    expect(withWorld?.authorAvatarUrl).toBe(
      'https://sns-avatar-qc.xhscdn.com/avatar/hd.jpg?sign=keep',
    );
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">标题</div>
        <div id="detail-desc"><span class="note-text">正文</span></div>
        <div class="author-wrapper">
          <img src="https://sns-avatar-qc.xhscdn.com/avatar/hd.jpg?imageMogr2/thumbnail/!100x100r&amp;sign=keep" alt="">
          <span class="username">阿岚</span>
        </div>
      </div>`;
    const domNote = parseXhsNote(document, URL, null);
    expect(domNote?.authorAvatarUrl).toBe(withWorld?.authorAvatarUrl);
  });

  it('DOM 降级保留正文原始换行，不误删展开态容器、不重复话题且排除评论头像噪音', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <div id="detail-title">长文笔记</div>
        <div id="detail-desc">
          <div class="note-text-expanded">
            <span class="note-text">第一行原文\n第二行原文<a id="hash-tag" class="tag">#露营</a></span>
            <button class="expand-btn">展开全文</button>
          </div>
        </div>
        <div class="author-wrapper">
          <img src="https://sns-avatar-qc.xhscdn.com/avatar/author-dom.jpg" alt="">
          <span class="username">阿岚</span>
        </div>
        <div class="swiper-slide"><img src="https://sns-webpic-qc.xhscdn.com/pic.jpg"></div>
        <div id="note-comments"><div class="comment-item"><img src="https://sns-avatar-qc.xhscdn.com/noise.jpg"><span class="username">评论作者</span></div></div>
      </div>`;
    const note = parseXhsNote(document, URL, null);
    expect(note?.desc).toBe('第一行原文\n第二行原文');
    expect(note?.tags).toEqual(['露营']);
    expect(note?.author).toBe('阿岚');
    expect(note?.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/author-dom.jpg');
    expect(note?.desc).not.toContain('展开全文');
    expect(note?.desc).not.toContain('#露营');
  });

  it('主世界话题独立末行：正文不再重复 #话题，多个话题各出现一次', async () => {
    document.body.innerHTML = '';
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        title: '标题',
        desc: '第一段正文\n#露营[话题]# #徒步[话题]#',
        tagList: [{ name: '露营' }, { name: '徒步' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/a.jpg' }],
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const markdown = result.article.markdown;
    expect(markdown).toContain('第一段正文\n\n![](https://sns-webpic-qc.xhscdn.com/a.jpg)');
    expect(markdown.trimEnd().endsWith('#露营 #徒步')).toBe(true);
    expect(markdown.match(/#露营/g)).toHaveLength(1);
    expect(markdown.match(/#徒步/g)).toHaveLength(1);
  });

  it('标签自带前导 # 时不会输出 ##双井号', async () => {
    document.body.innerHTML = '';
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        title: '双井号回归',
        desc: '正文内容',
        tagList: [{ name: '#新闻' }, { name: '##人物故事' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/a.jpg' }],
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('#新闻 #人物故事');
    expect(result.article.markdown).not.toContain('##新闻');
    expect(result.article.markdown).not.toContain('##人物故事');
  });

  it('视频笔记主世界流为空时仍保留时长与封面：封面卡在文案前且不混入轮播图', async () => {
    document.body.innerHTML = '';
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: {
        noteId: NOTE_ID,
        entry: {
          title: '视频标题',
          desc: '视频文案第一行\n第二行',
          type: 'video',
          user: { nickname: '阿岚', avatar: 'https://sns-avatar-qc.xhscdn.com/avatar/v.jpg' },
          time: 1725600000000,
          tagList: [{ name: '视频' }],
          imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/video-cover.jpg' }],
          video: { media: { stream: { h264: [] } }, capa: { duration: 30 } },
        },
        video: { masterUrl: null, duration: 30, width: null, height: null },
      },
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.videos?.[0]).toMatchObject({
      id: 'v1',
      poster: 'https://sns-webpic-qc.xhscdn.com/video-cover.jpg',
      durationMs: 30000,
      platform: 'xiaohongshu',
    });
    expect(article.videos?.[0]?.mediaUrl).toBeUndefined();
    expect(article.markdown.indexOf('<video data-ff-id="v1"')).toBeLessThan(
      article.markdown.indexOf('视频文案第一行'),
    );
    expect(article.markdown).not.toContain('![](');
    expect(article.markdown).toContain('视频文案第一行  \n第二行');
    expect(article.markdown.trimEnd().endsWith('#视频')).toBe(true);
    expect(article.authorAvatarUrl).toBe('https://sns-avatar-qc.xhscdn.com/avatar/v.jpg');
  });

  it('图文正文单换行输出为 Markdown 硬换行，话题仍独立末行', async () => {
    document.body.innerHTML = '';
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        title: '标题',
        desc: '第一行\n第二行\n#露营[话题]#',
        tagList: [{ name: '露营' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/a.jpg' }],
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('第一行  \n第二行\n\n');
    expect(result.article.markdown).not.toContain('第一行  \n第二行  \n#露营');
    expect(result.article.markdown.match(/#露营/g)).toHaveLength(1);
    expect(result.article.markdown.trimEnd().endsWith('#露营')).toBe(true);
  });

describe('小红书实况笔记', () => {
  it('主世界 imageList 的 livePhoto 伴生视频映射到采集图片 liveVideoUrl', async () => {
    const liveImg = 'https://sns-webpic-qc.xhscdn.com/live.jpg';
    const liveVideo = 'https://sns-video-hw.xhscdn.com/stream/live-h264.mp4';
    const note = noteFromMainWorld(
      URL,
      noteState({
        imageList: [
          {
            urlDefault: 'http://sns-webpic-qc.xhscdn.com/live.jpg',
            livePhoto: true,
            stream: { h264: [{ masterUrl: liveVideo }] },
          },
        ],
      }),
    );
    expect(note?.images).toEqual([liveImg]);
    expect(note?.liveVideos).toEqual({ [liveImg]: liveVideo });

    document.body.innerHTML = '<div id="app"></div>';
    const collected = await xiaohongshuSiteAdapter.collectImages?.(document, window, URL, {
      mainWorld: noteState({
        imageList: [
          {
            urlDefault: 'http://sns-webpic-qc.xhscdn.com/live.jpg',
            livePhoto: { stream: { h264: [{ masterUrl: liveVideo }] } },
          },
        ],
      }),
    });
    expect(collected?.images[0]?.liveVideoUrl).toBe(liveVideo);
  });

  it('实况标记存在但视频流缺失时不得把静态图 url 当成伴生视频', async () => {
    const liveImg = 'https://sns-webpic-qc.xhscdn.com/live.jpg';
    const note = noteFromMainWorld(
      URL,
      noteState({
        imageList: [
          {
            urlDefault: 'http://sns-webpic-qc.xhscdn.com/live.jpg',
            url: liveImg,
            livePhoto: true,
          },
        ],
      }),
    );
    expect(note?.images).toEqual([liveImg]);
    expect(note?.liveVideos).toEqual({});

    document.body.innerHTML = '<div id="app"></div>';
    const collected = await xiaohongshuSiteAdapter.collectImages?.(document, window, URL, {
      mainWorld: noteState({
        imageList: [
          {
            urlDefault: 'http://sns-webpic-qc.xhscdn.com/live.jpg',
            url: liveImg,
            livePhoto: { url: liveImg },
          },
        ],
      }),
    });
    expect(collected?.images[0]?.liveVideoUrl).toBeUndefined();
  });
});

describe('小红书真页缺陷回归：日期/噪音图/URL 去敏', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('content.md 头部日期与 item.published_at 一致，不被页面其它日期或抓取当天覆盖', async () => {
    document.head.innerHTML = `<script type="application/ld+json">{"@context":"https://schema.org","@type":"Article","headline":"日期回归","datePublished":"2026-12-23","publisher":{"@type":"Organization","name":"小红书"}}</script>`;
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container"><div class="swiper"><div class="swiper-slide" data-swiper-slide-index="0">
          <img src="https://sns-webpic-qc.xhscdn.com/date-cover.jpg" alt="">
        </div></div></div>
        <div class="author-wrapper"><span class="username">阿岚</span></div>
        <h1 id="detail-title">日期回归</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
        <div class="bottom-container"><span class="date">11-17</span></div>
        <p>发布日期：2026-12-23</p>
      </div>`;
    const world = {
      noteId: NOTE_ID,
      entry: {
        title: '日期回归',
        desc: '正文内容',
        user: { nickname: '阿岚' },
        time: Date.UTC(2026, 10, 17),
        tagList: [{ name: '追剧' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/date-cover.jpg' }],
      },
    };
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, { mainWorld: world });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.published_at).toBe('2026-11-17');
    expect(result.article.markdown).toContain('发布：2026-11-17');
    expect(result.article.markdown).not.toContain('2026-12-23');
    expect(result.article.snapshotHtml ?? '').toContain('11-17');
  });

  it('UTC 跨日仍按笔记本地 +08:00 取发布日，不早一天', async () => {
    // 2026-09-24 18:24:54 UTC === 2026-09-25 02:24:54 +08:00，页面显示 09-25。
    const crossing = Date.UTC(2026, 8, 24, 18, 24, 54);
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container"><div class="swiper"><div class="swiper-slide" data-swiper-slide-index="0">
          <img src="https://sns-webpic-qc.xhscdn.com/tz-cover.webp" alt="">
        </div></div></div>
        <div class="author-wrapper"><span class="username">阿岚</span></div>
        <h1 id="detail-title">跨日回归</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
        <div class="bottom-container"><span class="date">09-25</span></div>
      </div>`;
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        title: '跨日回归',
        desc: '正文内容',
        time: crossing,
        tagList: [{ name: '跨日' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/tz-cover.webp' }],
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.published_at).toBe('2026-09-25');
    expect(result.article.markdown).toContain('发布：2026-09-25');
    expect(result.article.markdown).not.toContain('2026-09-24');
    expect(result.article.snapshotHtml ?? '').toContain('09-25');
  });

  it('页面无真实更新日期时，不把采集日/dateModified 写成「更新」字段', async () => {
    document.head.innerHTML = `<script type="application/ld+json">{"@context":"https://schema.org","@type":"Article","headline":"无更新日期回归","datePublished":"2026-12-23","dateModified":"2026-12-23","publisher":{"@type":"Organization","name":"小红书"}}</script>`;
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container"><div class="swiper"><div class="swiper-slide" data-swiper-slide-index="0">
          <img src="https://sns-webpic-qc.xhscdn.com/update-cover.webp" alt="">
        </div></div></div>
        <div class="author-wrapper"><span class="username">阿岚</span></div>
        <h1 id="detail-title">无更新日期回归</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
      </div>
      <p>更新：2026-12-23</p>`;
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, {
      mainWorld: noteState({
        title: '无更新日期回归',
        desc: '正文内容',
        time: Date.UTC(2026, 8, 24, 18, 24, 54),
        tagList: [{ name: '回归' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/update-cover.webp' }],
      }),
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.published_at).toBe('2026-09-25');
    expect(result.article.markdown).toContain('*作者：阿岚 · 机构：小红书 · 发布：2026-09-25*');
    expect(result.article.markdown).not.toContain('更新');
    expect(result.article.markdown).not.toContain('2026-12-23');
    expect(result.article.snapshotHtml ?? '').not.toContain('2026-12-23');
    document.head.innerHTML = '';
  });

  it('页面日期写「今天」也不覆盖主世界已解析的发布日期', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <h1 id="detail-title">日期回归</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
        <div class="bottom-container"><span class="date">今天</span></div>
      </div>`;
    const note = parseXhsNote(document, URL, noteState({ time: Date.UTC(2026, 10, 17) }));
    expect(note?.publishedAt).toBe('2026-11-17');
  });

  it('快照里的 120×120 头像图与主世界小方图不进入 inlineImages，只保留正文/封面图与顺序', async () => {
    const cover = 'https://sns-webpic-qc.xhscdn.com/note-cover-1687.webp';
    const avatar = 'https://sns-webpic-qc.xhscdn.com/avatar-120.webp';
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container"><div class="swiper"><div class="swiper-slide" data-swiper-slide-index="0">
          <img src="${cover}" alt="">
        </div></div></div>
        <div class="author-wrapper">
          <img class="avatar-item" src="${avatar}" style="width:40px;height:40px" alt="">
          <span class="username">阿岚</span>
        </div>
        <h1 id="detail-title">噪音图回归</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
      </div>`;
    const world = {
      noteId: NOTE_ID,
      entry: {
        title: '噪音图回归',
        desc: '正文内容',
        user: { nickname: '阿岚' },
        time: Date.UTC(2026, 10, 17),
        tagList: [{ name: '追剧' }],
        imageList: [
          { urlDefault: cover, width: 1687, height: 1080 },
          { urlDefault: avatar, width: 120, height: 120 },
        ],
      },
    };
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, URL, { mainWorld: world });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.inlineImages).toEqual([cover]);
    expect(result.article.markdown).toContain(`![](${cover})`);
    expect(result.article.markdown).not.toContain('avatar-120');
    expect(result.article.snapshotHtml ?? '').not.toContain('avatar-120');
  });

  it('DOM 降级过滤 120×120 小方图，只保留正常轮播图', () => {
    document.body.innerHTML = `
      <div class="note-container">
        <h1 id="detail-title">DOM 降级</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
        <div class="media-container"><div class="swiper">
          <div class="swiper-slide" data-swiper-slide-index="0"><img src="https://sns-webpic-qc.xhscdn.com/dom-cover.webp"></div>
          <div class="swiper-slide" data-swiper-slide-index="1"><img width="120" height="120" src="https://sns-webpic-qc.xhscdn.com/dom-120.webp"></div>
        </div></div>
      </div>`;
    const note = parseXhsNote(document, URL, null);
    expect(note?.images).toEqual(['https://sns-webpic-qc.xhscdn.com/dom-cover.webp']);
  });

  it('source_url 去掉 xsec_token 等分享/跟踪参数并保留可识别笔记 URL，内容与快照不泄漏 token', async () => {
    const token = 'SECRET_TOKEN_abc123%3D';
    const rawUrl = `https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=${token}&xsec_source=pc_feed&share_from_user_hidden=true&utm_source=wechat&note_title=中文笔记`;
    const profileUrl = `https://www.xiaohongshu.com/user/profile/620cb0ec000000001000924d?channel_type=web_explore_feed&xsec_token=${token}&xsec_source=pc_user`;
    document.body.innerHTML = `
      <div class="note-container">
        <div class="media-container"><div class="swiper"><div class="swiper-slide" data-swiper-slide-index="0">
          <img src="https://sns-webpic-qc.xhscdn.com/url-cover.jpg" alt="">
        </div></div></div>
        <div class="author-wrapper"><a href="${profileUrl}"><span class="username">阿岚</span></a></div>
        <h1 id="detail-title">URL 去敏</h1>
        <div id="detail-desc"><span class="note-text">正文内容</span></div>
      </div>`;
    const world = {
      noteId: NOTE_ID,
      entry: {
        title: 'URL 去敏',
        desc: '正文内容',
        user: { nickname: '阿岚' },
        time: Date.UTC(2026, 10, 17),
        tagList: [{ name: '追剧' }],
        imageList: [{ urlDefault: 'https://sns-webpic-qc.xhscdn.com/url-cover.jpg' }],
      },
    };
    const result = await xiaohongshuSiteAdapter.extractArticle(document, window, rawUrl, { mainWorld: world });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.sourceUrl).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(xhsNoteId(article.sourceUrl!)).toBe(NOTE_ID);
    expect(article.markdown).not.toContain(token);
    expect(article.sourceUrl).not.toMatch(/xsec_token|share_|utm_/i);
    expect(article.privateSourceUrl).toBe(
      `https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=SECRET_TOKEN_abc123%3D`,
    );
    expect(article.privateSourceUrl).not.toMatch(/xsec_source|share_|utm_/i);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).not.toContain('xsec_token');
    expect(snapshot).not.toContain(token);
    expect(snapshot).toContain('https://www.xiaohongshu.com/explore/' + NOTE_ID);
    const payload = buildExtractedArticlePayload(
      article,
      { url: rawUrl, title: 'URL 去敏' },
      {},
    );
    expect(payload.source.url).toBe(`https://www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(payload.source.private_url).toBe(
      `https://www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=SECRET_TOKEN_abc123%3D`,
    );
    // 公开字段（标题/摘要/正文/快照/图片地址）不得带 token；私有字段只保留最小打开参数。
    expect(payload.source.url).not.toContain('xsec_token');
    expect(payload.article.markdown).not.toContain(token);
    expect(payload.article.html).not.toContain(token);
    expect(JSON.stringify(payload.images)).not.toContain(token);
  });

  it('scrubXhsUrlAttributes 清理属性/style/<style>/srcset 中所有 URL 与实体编码 token', () => {
    const clean = `https://www.xiaohongshu.com/explore/${NOTE_ID}`;
    const token = 'SECRET_STYLE_TOKEN';
    const root = document.createElement('div');
    root.innerHTML =
      `<style>.hero{background:url("${clean}?xsec_token=${token}&xsec_source=pc_feed&utm_source=x")}</style>` +
      `<div class="hero" style="background-image:url('${clean}?xsec_token=${token}&utm_source=x')"></div>` +
      `<a href="${clean}?foo=1&amp;xsec_token=${token}&amp;utm_source=x">链接</a>` +
      `<img srcset="${clean}?xsec_token=${token} 1x, https://example.com/a.jpg 2x">` +
      `<p>普通 URL ${clean}?xsec_token=${token} 文本</p>`;
    scrubXhsUrlAttributes(root);
    const html = root.innerHTML;
    expect(html).not.toContain(token);
    expect(html).not.toContain('xsec_token');
    expect(html).not.toContain('utm_source');
    expect(html).toContain(clean);
    expect(html).toContain('https://example.com/a.jpg');
    expect(scrubXhsUrlText(`background:url(${clean}?xsec_token=${token})`)).toBe(
      `background:url(${clean})`,
    );
    expect(scrubXhsUrlText('https://example.com/a.jpg?utm_source=keep')).toBe(
      'https://example.com/a.jpg?utm_source=keep',
    );
  });

  it('scrubXhsUrlText 处理协议相对、嵌套、实体 scheme、括号、fragment 与后缀且保留合法参数', () => {
    const clean = `https://www.xiaohongshu.com/explore/${NOTE_ID}`;
    const proto = `//www.xiaohongshu.com/explore/${NOTE_ID}`;
    expect(scrubXhsUrlText(`**${clean}?xsec_token=TOK**`)).toBe(`**${clean}**`);
    expect(scrubXhsUrlText(`Ends with ${clean}?xsec_token=TOK.`)).toBe(`Ends with ${clean}.`);
    expect(scrubXhsUrlText(`__${clean}?xsec_token=TOK__`)).toBe(`__${clean}__`);
    expect(scrubXhsUrlText(`~${clean}?xsec_token=TOK~`)).toBe(`~${clean}~`);
    expect(scrubXhsUrlText(`[link](${clean}?foo=(bar)&xsec_token=TOK)`)).toBe(
      `[link](${clean}?foo=(bar))`,
    );
    expect(scrubXhsUrlText(`[frag](${clean}?a=1#xsec_token=TOK)`)).toBe(
      `[frag](${clean}?a=1)`,
    );
    expect(scrubXhsUrlText(`[frag2](${clean}#section&xsec_token=TOK)`)).toBe(
      `[frag2](${clean}#section)`,
    );
    expect(scrubXhsUrlText(`[frag3](${clean}?a=1#section)`)).toBe(
      `[frag3](${clean}?a=1#section)`,
    );
    expect(scrubXhsUrlText(`[proto](${proto}?xsec_token=TOK)`)).toBe(`[proto](${proto})`);
    expect(
      scrubXhsUrlText(`https&#58;//www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=TOK`),
    ).toBe(`https&#58;//www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(
      scrubXhsUrlText(`https%3A//www.xiaohongshu.com/explore/${NOTE_ID}?xsec_token=TOK`),
    ).toBe(`https%3A//www.xiaohongshu.com/explore/${NOTE_ID}`);
    expect(
      scrubXhsUrlText(
        `https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${NOTE_ID}%3Fxsec_token%3DTOK`,
      ),
    ).toBe(`https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${NOTE_ID}`);
    expect(scrubXhsUrlText(`[redirect](https://example.com/go?u=${clean}?xsec_token=TOK)`)).toBe(
      `[redirect](https://example.com/go?u=${clean})`,
    );
    expect(
      scrubXhsUrlText(
        `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${NOTE_ID}%3Fxsec_token%3DTOK`,
      ),
    ).toBe(`https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${NOTE_ID}`);
    expect(
      scrubXhsUrlText(
        `https://www.xiaohongshu.com/user/profile/alice?tab=notes&xsec_token=TOK`,
      ),
    ).toBe('https://www.xiaohongshu.com/user/profile/alice?tab=notes');
    expect(
      scrubXhsUrlText('https://example.com/post?xsec_token=KEEP&utm_source=keep'),
    ).toBe('https://example.com/post?xsec_token=KEEP&utm_source=keep');
    expect(scrubXhsUrlText('//example.com/a?xsec_token=KEEP')).toBe(
      '//example.com/a?xsec_token=KEEP',
    );
    expect(scrubXhsUrlText(`*${clean}?xsec_token=TOK*`)).toBe(`*${clean}*`);
    expect(scrubXhsUrlText(`${clean}?q=a*b&xsec_token=TOK`)).toBe(`${clean}?q=a*b`);
    expect(
      scrubXhsUrlText(
        `https://example.com/go?u=https%253A%252F%252Fwww.xiaohongshu.com%252Fexplore%252F${NOTE_ID}%253Fxsec_token%253DTOK`,
      ),
    ).toBe(`https://example.com/go?u=https%253A%252F%252Fwww.xiaohongshu.com%252Fexplore%252F${NOTE_ID}`);
  });

  it('xhsPrivateOpenUrl 只保留 xsec_token；其它站点/非笔记/缺 token 返回空', () => {
    const id = '6b2a736d000000000902d745';
    expect(
      xhsPrivateOpenUrl(
        `https://www.xiaohongshu.com/explore/${id}?xsec_token=TOKEN123&xsec_source=pc_search&utm_source=wechat&share_from_user_hidden=true#hash`,
      ),
    ).toBe(`https://www.xiaohongshu.com/explore/${id}?xsec_token=TOKEN123`);
    expect(xhsPrivateOpenUrl(`https://www.xiaohongshu.com/explore/${id}`)).toBe('');
    expect(xhsPrivateOpenUrl(`https://www.xiaohongshu.com/explore`)).toBe('');
    expect(xhsPrivateOpenUrl(`https://example.com/explore/${id}?xsec_token=TOKEN`)).toBe('');
    expect(xhsPrivateOpenUrl(`https://www.xiaohongshu.com/user/profile/620cb0ec000000001000924d?xsec_token=TOKEN`)).toBe('');
    // 公开清洗契约保持不变：其它站点/公开分享链接仍剥离 xsec 等追踪参数。
    expect(
      cleanXhsUrl(`https://www.xiaohongshu.com/user/profile/620cb0ec000000001000924d?xsec_token=TOKEN&utm_source=x&channel_type=web`),
    ).toBe('https://www.xiaohongshu.com/user/profile/620cb0ec000000001000924d');
    const plain = sourceFromPage('https://example.com/post?utm_source=x', '普通网页');
    expect(plain).not.toHaveProperty('private_url');
  });

  it('scrubXhsUrlText round4 边界/编码矩阵：host 规范化、路径嵌套、合法 query 字符、分号、深层编码与 UTF-8', () => {
    const id = '6b2a736d000000000902d745';
    const clean = `https://www.xiaohongshu.com/explore/${id}`;
    const vectors: Array<[string, string]> = [
      ['HOST_DOT', `https://www.xiaohongshu.com./explore/${id}?xsec_token=TOK_HOST_DOT`],
      ['HOST_PCT', `https://%77ww.xiaohongshu.com/explore/${id}?xsec_token=TOK_HOST_PCT`],
      ['HOST_CASE', `https://WWW.XIAOHONGSHU.COM/explore/${id}?xsec_token=TOK_HOST_CASE`],
      ['HOST_UNICODE', `https://www。xiaohongshu。com/explore/${id}?xsec_token=TOK_HOST_UNICODE`],
      ['HOST_FULLWIDTH', `https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/${id}?xsec_token=TOK_HOST_FULLWIDTH`],
      ['HOST_PUNY', `https://xn--xiaohongshu-9za.com/explore/${id}?xsec_token=TOK_HOST_PUNY`],
      ['NESTED_PATH', `https://example.com/redirect/https://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_NESTED_PATH`],
      ['NESTED_PATH_PCT', `https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_NESTED_PATH_PCT`],
      ['FTP_OUTER', `ftp://example.com/go?u=https://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_FTP`],
      ['IDN_OUTER', `https://例子.com/go?u=https://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_IDN`],
      ['APOS', `${clean}?q=it's&xsec_token=TOK_APOS`],
      ['BRACE', `${clean}?q={a}&xsec_token=TOK_BRACE`],
      ['UNBAL', `${clean}?q=)&xsec_token=TOK_UNBAL`],
      ['BACKSLASH', `https://www.xiaohongshu.com\explore\${id}?xsec_token=TOK_BACKSLASH`],
      ['SEMI', `${clean}?q=1;xsec_token=TOK_SEMI`],
      ['FRAG_SEMI', `${clean}#section;xsec_token=TOK_FRAG_SEMI`],
      ['DOUBLE_KEY', `${clean}?%2578sec_token=TOK_DOUBLE_KEY`],
    ];
    for (const [name, url] of vectors) {
      for (const text of [url, `[${name}](${url})`, `前文 ${url} 后文`]) {
        const out = scrubXhsUrlText(text);
        expect(out).not.toContain('TOK_');
        expect(out.toLowerCase()).not.toContain('xsec_token');
      }
    }
    expect(scrubXhsUrlText(`${clean}?q=it's&xsec_token=TOK_APOS`)).toBe(`${clean}?q=it's`);
    expect(scrubXhsUrlText(`${clean}?q={a}&xsec_token=TOK_BRACE`)).toBe(`${clean}?q={a}`);
    expect(scrubXhsUrlText(`${clean}?q=)&xsec_token=TOK_UNBAL`)).toBe(`${clean}?q=)`);
    expect(scrubXhsUrlText(`${clean}?q=1;xsec_token=TOK_SEMI`)).toBe(`${clean}?q=1`);
    expect(scrubXhsUrlText(`${clean}#section;xsec_token=TOK_FRAG_SEMI`)).toBe(`${clean}#section`);
    expect(scrubXhsUrlText(`${clean}?%78sec_token=TOK_SINGLE_KEY`)).toBe(clean);
    expect(scrubXhsUrlText(`${clean}?q=1%26xsec_token%3DTOK_ENC_SEP`)).toBe(`${clean}?q=1`);
    expect(scrubXhsUrlText(`${clean}#section;%2578sec_token=TOK_FRAG_KEY`)).toBe(`${clean}#section`);
    expect(scrubXhsUrlText(`https://example.com/redirect/https://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_NESTED_PATH`)).toBe(
      `https://example.com/redirect/${clean}`,
    );
    expect(
      scrubXhsUrlText(`https://例子.com/go?u=${clean}?xsec_token=TOK_IDN`),
    ).toBe(`https://例子.com/go?u=${clean}`);
    expect(
      scrubXhsUrlText(
        `https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web&xsec_token=TOK_SEARCH`,
      ),
    ).toBe('https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web');
    expect(scrubXhsUrlText(`https://www.xiaohongshu.com/user/profile/alice?tab=notes&xsec_token=TOK`)).toBe(
      'https://www.xiaohongshu.com/user/profile/alice?tab=notes',
    );
    expect(
      scrubXhsUrlText('https://example.com/post?xsec_token=KEEP&utm_source=keep&type=note&source=web'),
    ).toBe('https://example.com/post?xsec_token=KEEP&utm_source=keep&type=note&source=web');

    const encodeOnce = (input: string): string => {
      let out = '';
      for (const byte of new TextEncoder().encode(input)) {
        const ch = String.fromCharCode(byte);
        out += /[A-Za-z0-9._~-]/.test(ch) ? ch : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`;
      }
      return out;
    };
    const raw = `${clean}?xsec_token=TOK_LAYER`;
    let encoded = raw;
    for (let layers = 1; layers <= 8; layers += 1) {
      encoded = encodeOnce(encoded);
      expect(scrubXhsUrlText(`x ${encoded} y`)).not.toContain('TOK_LAYER');
      expect(scrubXhsUrlText(`https://example.com/go?u=${encoded}`)).not.toContain('TOK_LAYER');
      expect(scrubXhsUrlText(`https://example.com/redirect/${encoded}`)).not.toContain('TOK_LAYER');
    }
    const utf8 = `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_UTF8%26next%3D%E4%B8%AD%E6%96%87`;
    const out = scrubXhsUrlText(utf8);
    expect(out).not.toContain('TOK_UTF8');
    expect(out).toContain('%E4%B8%AD%E6%96%87');
    expect(out).not.toContain('Ã');
    const utf8Path = `https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%E4%B8%AD%E6%96%87%3Fxsec_token%3DTOK_PATH_CN`;
    const outPath = scrubXhsUrlText(utf8Path);
    expect(outPath).not.toContain('TOK_PATH_CN');
    expect(outPath).toContain('%E4%B8%AD%E6%96%87');
    expect(outPath).not.toContain('Ã');
  });
});
it('scrubXhsUrlText round5 实体/编码路径/JSON-CSS escape 与保留矩阵', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const cases: Array<[string, string, string]> = [
    ['LT_ENTITY', `${clean}?q=&lt;x&gt;&xsec_token=TOK_LT_ENTITY`, `${clean}?q=&lt;x&gt;`],
    ['LT_DEC', `${clean}?q=&#60;x&#62;&xsec_token=TOK_LT_DEC`, `${clean}?q=&#60;x&#62;`],
    ['LT_HEX', `${clean}?q=&#x3c;x&#x3e;&xsec_token=TOK_LT_HEX`, `${clean}?q=&#x3c;x&#x3e;`],
    [
      'PATH_PROTO',
      `https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_PATH_PROTO`,
      `https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`,
    ],
    [
      'PATH_ALL',
      `https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_PATH_ALL`,
      `https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`,
    ],
    [
      'JSON_UNI',
      String.raw`https\u003a\u002f\u002fwww.xiaohongshu.com\u002fexplore\u002f${id}\u003fxsec_token\u003dTOK_JSON_UNI`,
      String.raw`https\u003a\u002f\u002fwww.xiaohongshu.com\u002fexplore\u002f${id}`,
    ],
    [
      'CSS_ESC',
      String.raw`https\3a \2f \2f www.xiaohongshu.com/explore/${id}\3f xsec_token=TOK_CSS_ESC`,
      String.raw`https\3a \2f \2f www.xiaohongshu.com/explore/${id}`,
    ],
  ];
  for (const [name, input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, name).toBe(expected);
    expect(out, name).not.toContain('TOK_');
  }
  const keeps = [
    'https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB',
    'https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes',
    'https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY',
    'https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web',
    'https://[::1]/page?xsec_token=KEEP_IPV6&utm_source=keep_v6',
    `${clean}?tab=notes`,
  ];
  for (const keep of keeps) {
    expect(scrubXhsUrlText(keep), keep).toBe(keep);
  }
  const nested = `https://example.com/go?u=${clean}?xsec_token=TOK_NESTED&utm_source=keep_outer`;
  const nestedOut = scrubXhsUrlText(nested);
  expect(nestedOut).not.toContain('TOK_NESTED');
  expect(nestedOut).toContain('utm_source=keep_outer');
  expect(nestedOut).toContain(clean);
  const xhsType = 'https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web&xsec_token=TOK_TYPE';
  const typeOut = scrubXhsUrlText(xhsType);
  expect(typeOut).not.toContain('TOK_TYPE');
  expect(typeOut).toContain('type=note');
  expect(typeOut).toContain('source=web');
  expect(typeOut).toContain('keyword=cat');
  const profile = `${clean}?tab=notes&xsec_token=TOK_PROFILE`;
  expect(scrubXhsUrlText(profile)).toBe(`${clean}?tab=notes`);
  const realBackslash = 'https://www.xiaohongshu.com\\explore\\' + id + '?xsec_token=TOK_BACKSLASH_REAL';
  const bsOut = scrubXhsUrlText(realBackslash);
  expect(bsOut).not.toContain('TOK_BACKSLASH_REAL');
  expect(bsOut).toContain(id);
  const nestedPct = `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_NESTED_PCT&utm_source=keep_outer`;
  const nestedPctOut = scrubXhsUrlText(nestedPct);
  expect(nestedPctOut).not.toContain('TOK_NESTED_PCT');
  expect(nestedPctOut).toContain('utm_source=keep_outer');
});


it('scrubXhsUrlText round6 独立编码/裸域名/编码分号/escape 归属与 1-12 层', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const cases: Array<[string, string, string]> = [
    ['SEMI_NESTED', `https://example.com/go?u=${clean}%3Bxsec_token%3DTOK_SEMI_NESTED`, `https://example.com/go?u=${clean}`],
    ['SEMI_NESTED_DOUBLE', `https://example.com/go?u=${clean}%253Bxsec_token%253DTOK_SEMI2`, `https://example.com/go?u=${clean}`],
    ['BARE_DOMAIN', `www.xiaohongshu.com/explore/${id}?xsec_token=TOK_BARE`, `www.xiaohongshu.com/explore/${id}`],
    ['BARE_ENCODED_HOST', `%77ww.xiaohongshu.com/explore/${id}?xsec_token=TOK_BARE_ENC`, `%77ww.xiaohongshu.com/explore/${id}`],
    ['BARE_SUBDOMAIN', `m.xiaohongshu.com/explore/${id}?xsec_token=TOK_BARE_SUB`, `m.xiaohongshu.com/explore/${id}`],
    [
      'DOUBLE_PATH_PROTO',
      `https://example.com/redirect/%252F%252Fwww.xiaohongshu.com%252Fexplore%252F${id}%253Fxsec_token%253DTOK_DP`,
      `https://example.com/redirect/%252F%252Fwww.xiaohongshu.com%252Fexplore%252F${id}`,
    ],
    [
      'INVALID_UTF8_NESTED',
      `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%FF%3Fxsec_token%3DTOK_UTF8`,
      `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F%FF`,
    ],
    ['TRIPLE_SLASH', `text ///www.xiaohongshu.com/explore/${id}?xsec_token=TOK_TRIPLE end`, `text ///www.xiaohongshu.com/explore/${id} end`],
    ['ENTITY_UPPER', `${clean}?q=&LT;x&GT;&xsec_token=TOK_ENT_UP`, `${clean}?q=&LT;x&GT;`],
    ['JSON_SLASH_ESCAPE', String.raw`https:\/\/www.xiaohongshu.com\/explore\/${id}?xsec_token=TOK_JSLASH`, String.raw`https:\/\/www.xiaohongshu.com\/explore\/${id}`],
    ['JSON_KEY_ESCAPE', String.raw`https://www.xiaohongshu.com/explore/${id}?xsec_token\u003dTOK_JKEY`, `https://www.xiaohongshu.com/explore/${id}`],
    ['CSS_UPPER', String.raw`https\3A \2F \2F www.xiaohongshu.com/explore/${id}\3F xsec_token=TOK_CSSUP`, String.raw`https\3A \2F \2F www.xiaohongshu.com/explore/${id}`],
    ['NONXHS_JSON_ESCAPE', String.raw`https\u003a\u002f\u002fexample.com\u002fpath?xsec_token=KEEP_JSON`, String.raw`https\u003a\u002f\u002fexample.com\u002fpath?xsec_token=KEEP_JSON`],
    ['NONXHS_CSS_ESCAPE', String.raw`https\3a \2f \2f example.com/path?xsec_token=KEEP_CSS`, String.raw`https\3a \2f \2f example.com/path?xsec_token=KEEP_CSS`],
    ['NESTED_OUTER_XSEC', `https://example.com/redirect/${clean}?xsec_token=TOK_INNER&xsec_token=KEEP_OUTER?x`, `https://example.com/redirect/${clean}`],
    ['NESTED_OUTER_UTM', `https://example.com/redirect/${clean}?xsec_token=TOK_PATH_NEST&utm_source=outer_keep`, `https://example.com/redirect/${clean}?utm_source=outer_keep`],
  ];
  for (const [name, input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, name).toBe(expected);
    expect(out, name).not.toContain('TOK_');
  }
  const encodeKeep = (input: string): string => {
    let out = '';
    for (const byte of new TextEncoder().encode(input)) {
      const ch = String.fromCharCode(byte);
      out += /[A-Za-z0-9._~-]/.test(ch) ? ch : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`;
    }
    return out;
  };
  const encodeAll = (input: string): string => {
    let out = '';
    for (const byte of new TextEncoder().encode(input)) out += `%${byte.toString(16).toUpperCase().padStart(2, '0')}`;
    return out;
  };
  const protoEnc = encodeKeep(`//www.xiaohongshu.com/explore/${id}?xsec_token=TOK_PROTO`);
  expect(scrubXhsUrlText(protoEnc)).toBe(`%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`);
  expect(scrubXhsUrlText(`%68ttps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_H`)).toBe(
    `%68ttps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`,
  );
  let keep = `${clean}?xsec_token=TOK_LAYER`;
  for (let n = 1; n <= 12; n += 1) {
    keep = encodeKeep(keep);
    expect(scrubXhsUrlText(keep), `keep_${n}`).not.toContain('TOK_');
  }
  for (const layers of [1, 2, 3, 4]) {
    let all = `${clean}?xsec_token=TOK_ALL`;
    for (let n = 0; n < layers; n += 1) all = encodeAll(all);
    const out = scrubXhsUrlText(all);
    expect(out, `all_${layers}`).not.toContain('TOK_');
    expect(out.length, `all_${layers}`).toBeLessThan(all.length);
  }
  const lineA = String.raw`- A: https:\3A \2F \2F example.com/x`;
  const lineB = `- B: https://example.com/redirect/${clean}?xsec_token=TOK_ESC&utm_source=outer_keep`;
  const doc = `${lineA}\n${lineB}\n`;
  const docOut = scrubXhsUrlText(doc);
  expect(docOut).toBe(`${lineA}\n- B: https://example.com/redirect/${clean}?utm_source=outer_keep\n`);
  expect(scrubXhsUrlText(lineA)).toBe(lineA);
});


it('scrubXhsUrlText round7 escape 晚出现/全敏感/编码边界/裸域名与实体保真', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const cases: Array<[string, string, string]> = [
    ['ESC_LATE_JSON', String.raw`${clean}/some/very/long/path\u003fxsec_token\u003dTOK_ELJ`, `${clean}/some/very/long/path`],
    ['ESC_LATE_CSS', String.raw`${clean}/some/very/long/path\3F xsec_token=TOK_ELC`, `${clean}/some/very/long/path`],
    ['ESC_CSS_KEY', String.raw`${clean}?xsec_token\3D TOK_CSSKEY`, clean],
    ['ESC_CSS_SHORT', String.raw`${clean}\3F xsec_token=TOK_ECS`, clean],
    ['MULTI_XSEC', `https://example.com/redirect/${clean}?xsec_token=TOK_M1&xsec_token=TOK_M2`, `https://example.com/redirect/${clean}`],
    ['MULTI_SRC', `https://example.com/redirect/${clean}?xsec_token=TOK_MS1&xsec_source=TOK_MS2&foo=1&xsec_token=TOK_MS3?x`, `https://example.com/redirect/${clean}?foo=1`],
    ['FIRST_SUFFIX', `https://example.com/redirect/${clean}?xsec_token=TOK_S?x&foo=1`, `https://example.com/redirect/${clean}?foo=1`],
    ['FIRST_SUFFIX_ONLY', `https://example.com/redirect/${clean}?xsec_token=TOK_S2?x`, `https://example.com/redirect/${clean}`],
    ['BARE_DOT', `www.xiaohongshu.com./explore/${id}?xsec_token=TOK_BD`, `www.xiaohongshu.com./explore/${id}`],
    ['BARE_PORT', `www.xiaohongshu.com:443/explore/${id}?xsec_token=TOK_BP`, `www.xiaohongshu.com:443/explore/${id}`],
    ['BARE_DOT_PORT', `www.xiaohongshu.com.:443/explore/${id}?xsec_token=TOK_BDP`, `www.xiaohongshu.com.:443/explore/${id}`],
    ['BARE_ENC_ALL', `%77ww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_BE`, `%77ww.xiaohongshu.com%2Fexplore%2F${id}`],
    ['BARE_ENC_DOTS', `www%2Exiaohongshu%2Ecom%2Fexplore%2F${id}%3Fxsec_token%3DTOK_BED`, `www%2Exiaohongshu%2Ecom%2Fexplore%2F${id}`],
    ['MIXED_SCHEME', `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_MHT`, `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`],
    ['MIXED_SCHEME2', `ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_MHT2`, `ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`],
    ['MIXED_LITERAL', `h%74tps://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_MHT3`, `h%74tps://www.xiaohongshu.com/explore/${id}`],
    ['ONE_SLASH', `%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_OS`, `%2Fwww.xiaohongshu.com%2Fexplore%2F${id}`],
    ['LIT_ONE_SLASH', `https:/www.xiaohongshu.com/explore/${id}?xsec_token=TOK_LOS`, `https:/www.xiaohongshu.com/explore/${id}`],
    ['ENC_ONE_SLASH_SCHEME', `https%3A%2Fwww.xiaohongshu.com/explore/${id}%3Fxsec_token%3DTOK_EOSS`, `https%3A%2Fwww.xiaohongshu.com/explore/${id}`],
    ['SCHEME_ENTITY', `https&#58;//www.xiaohongshu.com/explore/${id}?xsec_token=TOK_SE`, `https&#58;//www.xiaohongshu.com/explore/${id}`],
    ['SCHEME_PCT', `https%3A//www.xiaohongshu.com/explore/${id}?xsec_token=TOK_SP`, `https%3A//www.xiaohongshu.com/explore/${id}`],
    ['ENTITY_MIX', `${clean}?q=&#60;a&lt;b&xsec_token=TOK_MIX`, `${clean}?q=&#60;a&lt;b`],
    ['ENTITY_ONLY', `${clean}?xsec_token=TOK_EO&q=&#60;`, `${clean}?q=&#60;`],
    ['ENTITY_AMP', `${clean}?foo=1&amp;xsec_token=TOK_AMP`, `${clean}?foo=1`],
    ['ENTITY_AMP2', `${clean}?foo=1&amp;bar=2&amp;xsec_token=TOK_AMP2`, `${clean}?foo=1&amp;bar=2`],
  ];
  for (const [name, input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, name).toBe(expected);
    expect(out, name).not.toContain('TOK_');
  }
  for (const keep of [
    'https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web',
    'https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB',
    'https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes',
  ]) {
    expect(scrubXhsUrlText(keep), keep).toBe(keep);
  }
  const lineA = String.raw`- A: https:\3A \2F \2F example.com/x`;
  const lineB = `- B: https://example.com/redirect/${clean}?xsec_token=TOK_ESC&utm_source=outer_keep`;
  expect(scrubXhsUrlText(`${lineA}\n${lineB}\n`)).toBe(
    `${lineA}\n- B: https://example.com/redirect/${clean}?utm_source=outer_keep\n`,
  );
  expect(scrubXhsUrlText(`${lineB}\n${lineA}\n`)).toBe(
    `- B: https://example.com/redirect/${clean}?utm_source=outer_keep\n${lineA}\n`,
  );
  const once = scrubXhsUrlText(
    `https://example.com/redirect/${clean}?xsec_token=TOK_A&xsec_source=TOK_SRC&foo=1&xsec_token=TOK_B`,
  );
  expect(once).toBe(`https://example.com/redirect/${clean}?foo=1`);
  expect(scrubXhsUrlText(once)).toBe(once);
});


it('scrubXhsUrlText round8 编码分隔符/实体/全角/userinfo/大小写保持', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const fwHost = 'ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ';
  const cases: Array<[string, string, string]> = [
    [
      'AMP_BEFORE',
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}&foo%3Fxsec_token%3DTOK_AMP_BEFORE`,
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}&foo`,
    ],
    [
      'SEMI_BEFORE',
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id};foo%3Fxsec_token%3DTOK_SEMI_BEFORE`,
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id};foo`,
    ],
    [
      'AMP_ENC',
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%26foo%3Fxsec_token%3DTOK_AMP_ENC`,
      `h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%26foo`,
    ],
    ['PCT_Q', `${clean}%3Fxsec_token%3DTOK_PCTQ`, clean],
    ['ENT_Q', `${clean}&#63;xsec_token=TOK_ENTQ`, clean],
    ['HEX_Q', `${clean}&#x3f;xsec_token=TOK_HEXQ`, clean],
    ['QUEST', `${clean}&quest;xsec_token=TOK_QUEST`, clean],
    ['E59', `${clean}?foo=1&#59;xsec_token=TOK_E59&bar=2`, `${clean}?foo=1&bar=2`],
    ['E38', `${clean}?foo=1&#38;xsec_token=TOK_E38`, `${clean}?foo=1`],
    ['E3D', `${clean}?xsec_token&#x3d;TOK_E3D`, clean],
    ['E61', `${clean}?xsec_token&#61;TOK_E61`, clean],
    ['PCT_SEMI', `${clean}?foo=1%3Bxsec_token%3DTOK_PCT_SEMI`, `${clean}?foo=1`],
    ['PCT_AMP', `${clean}?foo=1%26xsec_token%3DTOK_PCT_AMP`, `${clean}?foo=1`],
    ['PCT_KEY', `${clean}?xsec%5Ftoken=TOK_PCT_KEY`, clean],
    ['DBL_KEY', `${clean}?%2578sec_token=TOK_DBL_KEY`, clean],
    ['FULLWIDTH', `${fwHost}/explore/${id}?xsec_token=TOK_FW`, `${fwHost}/explore/${id}`],
    ['USERINFO', `user@www.xiaohongshu.com/explore/${id}?xsec_token=TOK_UI`, `user@www.xiaohongshu.com/explore/${id}`],
    [
      'USERINFO_ENC',
      `user%3Apass%40www.xiaohongshu.com/explore/${id}?xsec_token=TOK_UIENC`,
      `user%3Apass%40www.xiaohongshu.com/explore/${id}`,
    ],
    [
      'NESTED_PCT_UTM',
      `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}%3Fxsec_token%3DTOK_NP&utm_source=keep_outer`,
      `https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F${id}&utm_source=keep_outer`,
    ],
    ['KEEP_ENTITIES', `${clean}?q=&#60;&#62;&quot;&apos;`, `${clean}?q=&#60;&#62;&quot;&apos;`],
    ['KEEP_HEX_ENTITIES', `${clean}?q=&#x3c;x&#x3e;`, `${clean}?q=&#x3c;x&#x3e;`],
  ];
  for (const [name, input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, name).toBe(expected);
    expect(out.toLowerCase(), name).not.toContain('tok_');
  }
  const keep =
    'https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web';
  expect(scrubXhsUrlText(keep)).toBe(keep);
  const encAllLower = (input: string): string => {
    const bytes = new TextEncoder().encode(input);
    let out = '';
    for (const byte of bytes) out += `%${byte.toString(16).padStart(2, '0')}`;
    return out;
  };
  const decodeOnce = (input: string): string => {
    const bytes = new TextEncoder().encode(input);
    const out: number[] = [];
    for (let i = 0; i < bytes.length; i += 1) {
      if (bytes[i] === 0x25 && i + 2 < bytes.length) {
        const hex = String.fromCharCode(bytes[i + 1]!, bytes[i + 2]!);
        if (/^[0-9a-f]{2}$/i.test(hex)) {
          out.push(parseInt(hex, 16));
          i += 2;
          continue;
        }
      }
      out.push(bytes[i]!);
    }
    return new TextDecoder().decode(new Uint8Array(out));
  };
  let layered = `https://www.xiaohongshu.com/explore/${id}?xsec_token=TOK_BIG_LOWER&foo=1`;
  const leafInput = layered;
  for (let i = 0; i < 3; i += 1) layered = encAllLower(layered);
  const layeredOut = scrubXhsUrlText(layered);
  expect(layeredOut).not.toBe(layered);
  expect(layeredOut.toLowerCase()).not.toContain('tok_big_lower');
  expect(layeredOut).toBe(layeredOut.toLowerCase()); // 原小写编码结构保持，不整体重编码为大写
  let decoded = layeredOut;
  for (let i = 0; i < 3; i += 1) decoded = decodeOnce(decoded);
  expect(decoded).toBe(leafInput.replace('?xsec_token=TOK_BIG_LOWER&', '?'));
});


it('scrubXhsUrlText round9 全角/分层分隔符/实体裸域名/嵌套片段与核心 parity', () => {
  const cases: Array<[string, string]> = [
    ["ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_SCHEME", "ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"],
    ["ｈｔｔｐｓ://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_MIX", "ｈｔｔｐｓ://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_ASCII_SCHEME", "https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745？xsec_token=SECRET_FW_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FW_AMP&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆xsec_token=SECRET_FW_AMP2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？xsec_token=SECRET_FW_PATH_Q", "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745"],
    ["ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745？xsec_token=SECRET_FW_BARE_Q", "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#63xsec_token=SECRET_NUM_NO_SEMI", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#x3F;xsec_token=SECRET_HEX_UPPER", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&Quest;xsec_token=SECRET_QUEST_CAP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_ENT_PCT_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Fxsec_token=SECRET_NAMED_PCT_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_DBL_ENT_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&foo%3Fxsec_token%3DSECRET_AFTER_AMP", "https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&foo"],
    ["https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745;foo%3Fxsec_token%3DSECRET_AFTER_SEMI", "https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745;foo"],
    ["https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_OUTER_UTM&utm_source=keep_outer", "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"],
    ["https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_OUTER_UTM&#59;utm_source=keep_outer", "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&#59;utm_source=keep_outer"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#59;xsec_token=SECRET_MID&#59;bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#59;bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_DROP&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_KEEP_SUFFIX&utm_source=drop", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCTVAL%3Fa%23b&utm_source=keep", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;x&#62;&#x3c;&#x3e;&quot;&apos;&#38;&#x26;", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;x&#62;&#x3c;&#x3e;&quot;&apos;&#38;&#x26;"],
    ["https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&q=&#60;&#62;&#59;&#63;", "https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&q=&#60;&#62;&#59;&#63;"],
    ["https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes", "https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"],
    ["https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY", "https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"],
    ["https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB", "https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?keyword=cat&type=note&source=web", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?keyword=cat&type=note&source=web"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_source=SECRET_SRC&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%3Bxsec_token%3DSECRET_PCT_SEMI%3Bbar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%3Bbar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23foo?xsec_token=SECRET_PCT_HASH_PATH", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Ffoo?xsec_token=SECRET_PCT_Q_PATH", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Ffoo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b&xsec_token=SECRET_AFTER_PCT_HASH", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb&xsec_token=SECRET_AFTER_PCT_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCT_HASH_VAL%23foo", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PCT_Q_VAL%3Ffoo", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%23bar&xsec_token=SECRET_FOO_HASH", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1%23bar"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23&#x3f;xsec_token=SECRET_MIX_HASH_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%23"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#35;bar&#63;xsec_token=SECRET_ENT_HASH_MIX", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#35;bar"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_END%23bar", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&xsec_token=SECRET_END%3Fbar", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b%26xsec_token%3DSECRET_NESTED_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%23b"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb%26xsec_token%3DSECRET_NESTED_Q2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&q=a%3Fb"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag?xsec_token=SECRET_FRAG_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag&#63;xsec_token=SECRET_FRAG_ENTQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag%3Fxsec_token%3DSECRET_FRAG_PCT", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Fxsec_token=SECRET_PERCNT_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&equals;SECRET_EQUALS", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec&lowbar;token=SECRET_LOWBAR", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec&lowbar;token&equals;SECRET_LOWBAR_EQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&percnt;3Bxsec_token=SECRET_PERCNT_SEMI", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x3d;SECRET_HEX_EQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#61;SECRET_DEC_EQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x3D;SECRET_HEX_EQ_UP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#x003d;SECRET_HEX_EQ_LEAD0", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&num;61;SECRET_NUM_61", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&num;61;SECRET_NUM_61"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&equals;SECRET_EQUALS2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["www&period;xiaohongshu&period;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_PERIOD_HOST", "www&period;xiaohongshu&period;com/explore/6b2a736d000000000902d745"],
    ["https&colon;//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_COLON_SCHEME", "https&colon;//www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https&sol;&sol;www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_SOL_SCHEME", "https&sol;&sol;www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENT_SEP&percnt;3Ffoo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&percnt;3Fxsec_token=SECRET_PERCNT_A", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&percnt;26xsec_token&percnt;3DSECRET_PERCNT_B", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;&#62;&#x3c;&#x3e;&quot;&apos;&xsec_token=SECRET_P1&utm_source=drop", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#60;&#62;&#x3c;&#x3e;&quot;&apos;"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#38;b&xsec_token=SECRET_P2&utm_source=drop", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#38;b"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#x26;b&xsec_token=SECRET_P3&utm_source=drop", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a&#x26;b"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#37;3Fx&#37;23y&xsec_token=SECRET_P4&utm_source=drop", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=&#37;3Fx&#37;23y"],
    ["https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_P5&utm_source=keep_outer", "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"],
    ["https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&profile=keep", "https://example.com/post?xsec_token=KEEP_NONXHS&utm_source=keep&type=note&source=web&profile=keep"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?profile=keep&type=note&source=web&keyword=cat", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?profile=keep&type=note&source=web&keyword=cat"],
    ["https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes", "https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes"],
    ["https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY", "https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY"],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    if (!input.includes('&num;61;')) {
      expect(out.toLowerCase(), input).not.toContain('secret_');
    }
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
});


it('scrubXhsUrlText round10 归一化顺序/兼容标点/percent key/深层嵌套/非 XHS 与伪 host parity', () => {
  const cases: Array<[string, string]> = [
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆#38;xsec_token=SECRET_FWAMP_SEP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆amp;xsec_token=SECRET_FWAMP_AMP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token＆#61;SECRET_FWAMP_EQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745＆#63;xsec_token=SECRET_FWAMP_Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["www＆period;xiaohongshu＆period;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE", "www＆period;xiaohongshu＆period;com/explore/6b2a736d000000000902d745"],
    ["www＆#46;xiaohongshu＆#46;com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE2", "www＆#46;xiaohongshu＆#46;com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_PCTFWKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E%EF%BC%9DSECRET_PCTFWKEYEQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745﹖xsec_token=SECRET_SMALLQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹠xsec_token=SECRET_SMALLAMP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token﹦SECRET_SMALLEQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔xsec_token=SECRET_SMALLSEMI", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https:∕∕www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FRAC", "https:∕∕www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://foo%3Fx.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo&xsec_token=SECRET_PSEUDO", "https://foo%3Fx.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo"],
    ["https://evil.com%2Fwww.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo2&xsec_token=SECRET_PSEUDO2", "https://evil.com%2Fwww.xiaohongshu.com/explore/6b2a736d000000000902d745?utm_source=keep_pseudo2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_DEEP9", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_DEEP12", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745＆#63;xsec_token=SECRET_FWSEP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/page?q=foo?xsec_token=KEEP_NEST_PLAIN", "https://example.com/page?q=foo?xsec_token=KEEP_NEST_PLAIN"],
    ["https://example.com/page?next=https://example.com/x?xsec_token=KEEP_NEST_URL", "https://example.com/page?next=https://example.com/x?xsec_token=KEEP_NEST_URL"],
    ["https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NEST_ENC", "https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NEST_ENC"],
    ["https://example.com/page?next=https://example.com/x&xsec_token=KEEP_NEST_AMP", "https://example.com/page?next=https://example.com/x&xsec_token=KEEP_NEST_AMP"],
    ["https://example.com/page?q=foo#xsec_token=KEEP_FRAG", "https://example.com/page?q=foo#xsec_token=KEEP_FRAG"],
    ["https://example.com/page?xsec_token=KEEP_DIRECT&utm_source=keep", "https://example.com/page?xsec_token=KEEP_DIRECT&utm_source=keep"],
    ["https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NN", "https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_NN"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#38;xsec_token=SECRET_FWAMP_VALUE", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E&#61;SECRET_PCTFWKEY_ENTEQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%25EF%25BD%2598%25EF%25BD%2593%25EF%25BD%2585%25EF%25BD%2583%25EF%BC%25BF%25EF%25BD%2594%25EF%25BD%258F%25EF%25BD%258B%25EF%25BD%2585%25EF%25BD%258E=SECRET_PCTFWKEY_DBL", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#xff1f;xsec_token=SECRET_ENTFWQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?&#xff58;&#xff53;&#xff45;&#xff43;&#xff3f;&#xff54;&#xff4f;&#xff4b;&#xff45;&#xff4e;=SECRET_ENTFWKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token﹦SECRET_SMALL_NE", "https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1﹔bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo﹖xsec_token=SECRET_SMALLQKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo"],
    ["ｗｗｗ＆period;ｘｉａｏｈｏｎｇｓｈｕ＆period;ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWAMP_BARE3", "ｗｗｗ＆period;ｘｉａｏｈｏｎｇｓｈｕ＆period;ｃｏｍ/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag＆#63;xsec_token=SECRET_FWAMP_FRAG", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745#frag"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1＆amp;amp;#38;xsec_token=SECRET_FWAMP_DBL", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？foo=1＆xsec_token=SECRET_FW_ALL", "ｈｔｔｐｓ：／／ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ／explore／6b2a736d000000000902d745？foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a#xsec_token=SECRET_HASHVAL", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=a"],
    ["https%2525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON10&foo=1", "https%2525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON12&foo=1", "https%25252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%2525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON13&foo=1", "https%2525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON14&foo=1", "https%252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON15&foo=1", "https%25252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON20&foo=1", "https%252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON24&foo=1", "https%25252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NESTCOLON25&foo=1", "https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525253Fxsec_token=SECRET_NESTQ10&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525253Fxsec_token=SECRET_NESTQ12&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525253Fxsec_token=SECRET_NESTQ13&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525253Fxsec_token=SECRET_NESTQ14&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525253Fxsec_token=SECRET_NESTQ15&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525253Fxsec_token=SECRET_NESTQ20&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NESTENT{n}&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_PCTFWKEY2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%26%23x78%3Bsec_token=SECRET_PCTENTKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&%EF%BD%95%EF%BD%94%EF%BD%8D%EF%BC%BF%EF%BD%93%EF%BD%8F%EF%BD%95%EF%BD%92%EF%BD%83%EF%BD%85=keep", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWPCTHOST", "www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745"],
    ["https％3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FWPCTSCHEME", "https％3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_FWPCTHOST2", "www％2Exiaohongshu％2Ecom/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745％3Fxsec_token=SECRET_FWPCTPATHQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Fxsec_token=SECRET_PCTPATHQEQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%3Fxsec_token%3DSECRET_PCTPATHQNOEQ", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_FWQPCTFWKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#59;xsec_token=SECRET_FWSEMIVAL", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆amp;#38;xsec_token=SECRET_FWAMPAMPENT", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo％26xsec_token％3DSECRET_FWPCTAMP", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo＆#63;xsec_token=SECRET_FWQENTITY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_E1&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#38;xsec_token=SECRET_E2&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#63;xsec_token=SECRET_E3&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#38;xsec_token=SECRET_E4&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#35;bar&xsec_token=SECRET_E5", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#35;bar"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo&amp;#38;xsec_token=SECRET_E6", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?q=foo"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_E7&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
});

it('scrubXhsUrlText round11 NFKC/entity-percent/dynamic layers/non-XHS/fail-closed parity', () => {
  const cases: [string, string][] = [
    ["https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC26&foo=1", "https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC30&foo=1", "https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC35&foo=1", "https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC39&foo=1", "https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC40&foo=1", "https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC41&foo=1", "https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC42&foo=1", "https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC45&foo=1", "https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC48&foo=1", "https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC49&foo=1", "https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ41&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ48&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ49&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE9&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE12&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE20&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE30&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE48&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE49&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ", "https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ"],
    ["https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ", "https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ"],
    ["https://example.com/page?xsec_token%3DKEEP_ENC_ONLY", "https://example.com/page?xsec_token%3DKEEP_ENC_ONLY"],
    ["https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1", "https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1"],
    ["https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer", "https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_E1&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#38;xsec_token=SECRET_E2&bar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"],
    ["https:\u2215\u2215\uff57\uff57\uff57\uff0e\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\uff0e\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745?xsec_token=SECRET_FRACFW", "https:\u2215\u2215\uff57\uff57\uff57\uff0e\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\uff0e\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745"],
    ["https\u2236//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_RATIO", "https\u2236//www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NXHS&utm_source=keep_outer", "https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&utm_source=keep_outer"],
    ["www\u2024xiaohongshu\u2024com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DOT", "www\u2024xiaohongshu\u2024com/explore/6b2a736d000000000902d745"],
    ["www\u2024xiaohongshu\u2024com/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_NFKC_DOT2", "www\u2024xiaohongshu\u2024com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745\ufe16xsec_token=SECRET_FE16Q", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1\ufe14xsec_token=SECRET_FE14", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745\u2047xsec_token=SECRET_2047", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https\ufe13//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FE13", "https\ufe13//www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token\u207cSECRET_207C", "https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token\u208cSECRET_208C", "https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https\u205a//\uff57\uff57\uff57\u2024\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\u2024\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DSH", "https\u205a//\uff57\uff57\uff57\u2024\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\u2024\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745"],
    ["www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT1", "www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"],
    ["www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_ENTPCT2", "www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745"],
    ["https&#37;3A//\uff57\uff57\uff57\uff0e\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\uff0e\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTFW", "https&#37;3A//\uff57\uff57\uff57\uff0e\uff58\uff49\uff41\uff4f\uff48\uff4f\uff4e\uff47\uff53\uff48\uff55\uff0e\uff43\uff4f\uff4d/explore/6b2a736d000000000902d745"],
    ["https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT", "https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTHOST", "https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_ENTPCTPATH", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_ENTPCTKEY", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["www\u2025xiaohongshu\u2025com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2025", "www\u2025xiaohongshu\u2025com/explore/6b2a736d000000000902d745"],
    ["www\u2026xiaohongshu\u2026com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2026", "www\u2026xiaohongshu\u2026com/explore/6b2a736d000000000902d745"],
    ["https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC41&foo=1", "https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC64&foo=1", "https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC128&foo=1", "https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE49&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE64&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_NE80&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;xsec_token=SECRET_OVERENT&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;&amp;#63;foo=1"],
    ["https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_OVERPCT&foo=1", "https%252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE9&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE49&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE64&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE80&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_OVERENT&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63&foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_A&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Ffoo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_B&foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;26xsec_token=SECRET_C", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://example.com/go?u=https&#37;3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745%3Fxsec_token%3DSECRET_D&utm_source=keep_outer", "https://example.com/go?u=https&#37;3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"],
    ["https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&#37;3Fxsec_token%3DSECRET_E&utm_source=keep_outer", "https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F6b2a736d000000000902d745&utm_source=keep_outer"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_F&#37;26foo=1", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"],
    ["www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_G&foo=1", "www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745&#37;3Ffoo=1"],
    ["www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_H&foo=1", "www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?foo=1"],
    ["https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_I&foo=1", "https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"],
    ["https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;3Bxsec_token=SECRET_J&#37;3Bbar=2", "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&#37;3Bbar=2"],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  const overPercent = `https%${'25'.repeat(3000)}3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_R11_OVER_PCT&foo=1`;
  expect(scrubXhsUrlText(overPercent)).toBe(
    `https%${'25'.repeat(3000)}3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1`,
  );
  const overEntity = `https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&${'amp;'.repeat(3000)}#63;xsec_token=SECRET_R11_OVER_ENT&foo=1`;
  expect(scrubXhsUrlText(overEntity)).toBe(
    `https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&${'amp;'.repeat(3000)}#63&foo=1`,
  );
  const prefixed = scrubXhsUrlText(`keep ${overPercent} tail`);
  expect(prefixed).not.toContain('SECRET_');
  expect(prefixed).toContain('keep ');
  expect(prefixed).toContain(' tail');
}, 20000);

it('native NFKC matches the full Unicode 16 fixture shared with the core table', () => {
  const fixture = readFileSync(resolve(process.cwd(), '..', 'crates', 'core', 'tests', 'fixtures', 'nfkc_unicode.tsv'), 'utf8');
  let checked = 0;
  for (const line of fixture.split(/\r?\n/)) {
    if (!line || line.startsWith('#')) continue;
    const [cpHex, outHex] = line.split('\t');
    if (!cpHex || !outHex) throw new Error(`bad fixture line: ${line}`);
    const cp = parseInt(cpHex, 16);
    const expected = outHex.split(/\s+/).map((h) => String.fromCodePoint(parseInt(h, 16))).join('');
    expect(String.fromCodePoint(cp).normalize('NFKC'), `U+${cp.toString(16)}`).toBe(expected);
    checked += 1;
  }
  expect(checked).toBe(4964);
  expect('\u2024'.normalize('NFKC')).toBe('.');
  expect('\u2047'.normalize('NFKC')).toBe('??');
  expect('\ufe16'.normalize('NFKC')).toBe('?');
  expect('\ufe14'.normalize('NFKC')).toBe(';');
  expect('\u207c'.normalize('NFKC')).toBe('=');
  expect('\u208c'.normalize('NFKC')).toBe('=');
  expect('\u2025'.normalize('NFKC')).toBe('..');
  expect('\u2026'.normalize('NFKC')).toBe('...');
});


it('scrubXhsUrlText round12 全角标点/NFKC 斜杠 host/Unicode 空白/长 host 与共享深层预算 parity', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const deep = (value: string, layers: number): string =>
    Array.from(new TextEncoder().encode(value), (byte) =>
      `%${'25'.repeat(layers - 1)}${byte.toString(16).toUpperCase().padStart(2, '0')}`,
    ).join('');
  const cases: [string, string][] = [];
  for (const ch of ['，', '。', '、', '！', '：', '）', '】', '》']) {
    cases.push([
      `https://www.xiaohongshu.com：443/explore/${id}?foo=1${ch}2&xsec_token=SECRET_R12_FWQ`,
      `https://www.xiaohongshu.com：443/explore/${id}?foo=1${ch}2`,
    ]);
    cases.push([
      `${clean}${ch}foo?xsec_token=SECRET_R12_FWP`,
      `${clean}${ch}foo`,
    ]);
    cases.push([
      `${clean}?foo=1${ch}2&xsec_token=SECRET_R12_FWQB`,
      `${clean}?foo=1${ch}2`,
    ]);
    cases.push([
      `www.xiaohongshu.com/explore/${id}${ch}foo?xsec_token=SECRET_R12_FWBP`,
      `www.xiaohongshu.com/explore/${id}${ch}foo`,
    ]);
  }
  for (const ch of ['℀', '℁', '℅', '℆']) {
    cases.push([
      `https://${ch}.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R12_2100`,
      `https://${ch}.xiaohongshu.com/explore/${id}`,
    ]);
  }
  const spaces = [0x00a0, ...Array.from({ length: 11 }, (_, i) => 0x2000 + i), 0x202f, 0x205f, 0x3000];
  for (const cp of spaces) {
    const ch = String.fromCodePoint(cp);
    cases.push([
      `${clean}${ch}foo?xsec_token=SECRET_R12_WS_P`,
      `${clean}${ch}foo`,
    ]);
    cases.push([
      `${clean}?foo=${ch}&xsec_token=SECRET_R12_WS_Q`,
      `${clean}?foo=${ch}`,
    ]);
  }
  const longHost = `https://${'a'.repeat(2100)}.example.com/page?xsec_token=KEEP_LONGHOST_R12`;
  cases.push([longHost, longHost]);
  const deepValue = deep('KEEP_DEEPVAL', 100);
  const nonXhsDeep = `https://example.com/page?xsec_token=${deepValue}`;
  cases.push([nonXhsDeep, nonXhsDeep]);
  const fooDeep = deep('v', 100);
  cases.push([
    `${clean}?foo=${fooDeep}&xsec_token=SECRET_R12_FOODEEP`,
    `${clean}?foo=${fooDeep}`,
  ]);
  cases.push([
    `${clean}/${deep('xsec_token', 100)}=SECRET_R12_PATH`,
    `${clean}/`,
  ]);
  cases.push([
    `${clean}#${deep('xsec_token', 100)}=SECRET_R12_FRAG`,
    clean,
  ]);
  cases.push([
    `${clean}?${deep('xsec_token', 500)}=SECRET_R12_KEY500&foo=1`,
    `${clean}?foo=1`,
  ]);
  const nestedInner = deep(`${clean}?xsec_token=SECRET_R12_NEST`, 50);
  cases.push([
    `https://example.com/go?u=${nestedInner}&utm_source=keep_outer`,
    `https://example.com/go?u=${deep(clean, 50)}&utm_source=keep_outer`,
  ]);
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  for (const layers of [20, 25, 100]) {
    const value = deep('v', layers);
    const start = Date.now();
    const out = scrubXhsUrlText(
      `www.xiaohongshu.com/explore/${id}?foo=${value}&xsec_token=SECRET_R12_TW`,
    );
    expect(Date.now() - start).toBeLessThan(1000);
    expect(out).toBe(`www.xiaohongshu.com/explore/${id}?foo=${value}`);
    const nonXhsInput = `https://example.com/page?xsec_token=${deep('KEEP_DEEPVAL', layers)}`;
    const start2 = Date.now();
    expect(scrubXhsUrlText(nonXhsInput)).toBe(nonXhsInput);
    expect(Date.now() - start2).toBeLessThan(1000);
  }
  expect(scrubXhsUrlText(longHost)).toContain('xsec_token=KEEP_LONGHOST_R12');
});

it('scrubXhsUrlText round13 全角标点 NFKC 视图/合成斜杠裸域前缀/长 host 转义与共享预算 parity', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const cases: [string, string][] = [];
  for (const ch of ['，', '。', '、', '！', '：', '）', '】', '》']) {
    cases.push([
      `${clean}${ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQ`,
      `${clean}${ch}foo`,
    ]);
    cases.push([
      `${clean}${ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＆bar＝1＆ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQ2`,
      `${clean}${ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＆bar＝1`,
    ]);
    cases.push([
      `www.xiaohongshu.com/explore/${id}${ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_FWQB`,
      `www.xiaohongshu.com/explore/${id}${ch}foo`,
    ]);
  }
  cases.push([
    `${clean}：foo？𝐱𝐬𝐞𝐜＿𝐭𝐨𝐤𝐞𝐧＝SECRET_R13_BOLD`,
    `${clean}：foo`,
  ]);
  cases.push([
    `https://www。xiaohongshu。com/explore/${id}?xsec_token=SECRET_R13_FWDOT`,
    `https://www。xiaohongshu。com/explore/${id}`,
  ]);
  cases.push([
    `www℀.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R13_MULTI é`,
    `www℀.xiaohongshu.com/explore/${id} é`,
  ]);
  cases.push([
    `${clean}：foo ?xsec_token=SECRET_R13_SPACE`,
    `${clean}：foo `,
  ]);
  cases.push([
    `${clean}?foo=1：2 bar=3&xsec_token=SECRET_R13_QSP`,
    `${clean}?foo=1：2 bar=3`,
  ]);
  const keepSecond = `${clean}。https://example.com/path?utm_source=keep_second_r13&x=1`;
  cases.push([keepSecond, keepSecond]);
  const keepProse = `${clean}。请点击?foo=1&utm_source=keep_prose_r13`;
  cases.push([keepProse, keepProse]);
  cases.push([
    `${clean}：foo？xsec_token=SECRET_R13_BEFORE_SPACE https://example.com/path?utm_source=keep_second2&x=1`,
    `${clean}：foo https://example.com/path?utm_source=keep_second2&x=1`,
  ]);
  cases.push([
    `${clean}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_S1 ${clean}。foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_S2`,
    `${clean}：foo ${clean}。foo`,
  ]);
  for (const prefix of ['www℀', 'foo℀', 'www℁', 'www℅', 'www℆', 'www-℀', 'www.℀', 'foo/℀']) {
    const host = `${prefix}.xiaohongshu.com/explore/${id}`;
    cases.push([`${host}?xsec_token=SECRET_R13_SYN`, host]);
  }
  const nonXhs = 'https://foo℀.example.com/page?utm_source=keep_nx_r13&xsec_token=KEEP_NX_R13';
  cases.push([nonXhs, nonXhs]);
  cases.push([
    `https://evil℀.xiaohongshu.com/explore/${id}?utm_source=keep_ev_r13&xsec_token=SECRET_R13_EV`,
    `https://evil℀.xiaohongshu.com/explore/${id}`,
  ]);
  const jsonFwq =
    '{"u":"https:\\/\\/www.xiaohongshu.com\\/explore\\/' +
    `${id}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_JSON"}`;
  cases.push([
    jsonFwq,
    '{"u":"https:\\/\\/www.xiaohongshu.com\\/explore\\/' + `${id}：foo"}`,
  ]);
  const jsonSyn =
    '{"u":"www℀.xiaohongshu.com\\/explore\\/' +
    `${id}?xsec_token=SECRET_R13_JSONSYN"}`;
  cases.push([
    jsonSyn,
    '{"u":"www℀.xiaohongshu.com\\/explore\\/' + `${id}"}`,
  ]);
  const ctl = (n: number) => String.fromCharCode(n);
  const cssControl =
    `background:url(https${ctl(3)}a ${ctl(2)}f ${ctl(2)}f www.xiaohongshu.com${ctl(2)}f explore${ctl(2)}f ${id}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_CSS)`;
  cases.push([
    cssControl,
    `background:url(https${ctl(3)}a ${ctl(2)}f ${ctl(2)}f www.xiaohongshu.com${ctl(2)}f explore${ctl(2)}f ${id}：foo)`,
  ]);
  const cssHex =
    `background\\3a url(https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f ${id}?xsec_token=SECRET_R13_CSS2)`;
  cases.push([
    cssHex,
    `background\\3a url(https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f ${id})`,
  ]);
  const longUtf8 = `https://${'é'.repeat(1025)}.example.com/page?xsec_token=KEEP_LONGUTF8_R13`;
  cases.push([longUtf8, longUtf8]);
  const longAscii = `https://${'a'.repeat(2100)}.example.com/page?xsec_token=KEEP_LONGASCII_R13`;
  cases.push([longAscii, longAscii]);
  const longXhs = `https://${'a'.repeat(2100)}.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R13_LONGXHS`;
  cases.push([
    longXhs,
    `https://${'a'.repeat(2100)}.xiaohongshu.com/explore/${id}`,
  ]);
  const longUtf8Xhs = `https://${'é'.repeat(1025)}.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R13_LONGUTF8XHS`;
  cases.push([
    longUtf8Xhs,
    `https://${'é'.repeat(1025)}.xiaohongshu.com/explore/${id}`,
  ]);
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  const manyInput = `${clean}${'，'.repeat(20000)}x?xsec_token=SECRET_R13_FWPERF&foo=1`;
  const manyExpected = `${clean}${'，'.repeat(20000)}x?foo=1`;
  const manyStart = Date.now();
  const manyOut = scrubXhsUrlText(manyInput);
  const manyElapsed = Date.now() - manyStart;
  expect(manyOut).toBe(manyExpected);
  expect(manyOut).not.toContain('SECRET_');
  expect(manyElapsed).toBeLessThan(500);
  expect(scrubXhsUrlText(manyOut)).toBe(manyOut);
});

it('scrubXhsUrlText round14 嵌入链接/长 host percent/多 URL 线性/无效 host/裸第二 URL/预算降级 parity', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const deep = (value: string, layers: number): string => {
    const bytes = new TextEncoder().encode(value);
    let out = '';
    for (const byte of bytes) {
      out += '%';
      for (let i = 1; i < layers; i += 1) out += '25';
      out += byte.toString(16).toUpperCase().padStart(2, '0');
    }
    return out;
  };
  const cases: [string, string][] = [
    [
      `${clean}：foo?link=https://example.com&xsec_token=SECRET_R14_PQ1`,
      `${clean}：foo?link=https://example.com`,
    ],
    [
      `${clean}?foo=1：link=https://example.com&xsec_token=SECRET_R14_PQ2`,
      `${clean}?foo=1：link=https://example.com`,
    ],
    [
      `${clean}：foo?link=www.xiaohongshu.com&xsec_token=SECRET_R14_PQ3`,
      `${clean}：foo?link=www.xiaohongshu.com`,
    ],
    [
      `${clean}：foo?link=https://www.xiaohongshu.com/explore/${id}&xsec_token=SECRET_R14_PQ4`,
      `${clean}：foo?link=https://www.xiaohongshu.com/explore/${id}`,
    ],
    [
      `${clean}：foo?link=https%3A%2F%2Fexample.com&xsec_token=SECRET_R14_EMB`,
      `${clean}：foo?link=https%3A%2F%2Fexample.com`,
    ],
    [
      `${clean}：foo?link=ｈｔｔｐｓ：／／example.com&xsec_token=SECRET_R14_FWL`,
      `${clean}：foo?link=ｈｔｔｐｓ：／／example.com`,
    ],
    [
      `${clean}：foo/https://example.com?xsec_token=SECRET_R14_PATH`,
      `${clean}：foo/https://example.com`,
    ],
    [
      `${clean}：a！b?link=https://example.com&xsec_token=SECRET_R14_MPL`,
      `${clean}：a！b?link=https://example.com`,
    ],
    [
      `${clean}?foo=1：xsec_token=SECRET_R14_TBLA&link=https://example.com&bar=1`,
      `${clean}?foo=1：&link=https://example.com&bar=1`,
    ],
    [
      `https://www。。xiaohongshu.com/explore/${id}?xsec_token=SECRET_R14_APD`,
      `https://www。。xiaohongshu.com/explore/${id}`,
    ],
    [
      `https://${'a'.repeat(2050)}%2Exiaohongshu.com/explore/${id}?xsec_token=SECRET_R14_LH`,
      `https://${'a'.repeat(2050)}%2Exiaohongshu.com/explore/${id}`,
    ],
    [
      `https://${'a'.repeat(2050)}%2Ewww%2Exiaohongshu%2Ecom/explore/${id}?xsec_token=SECRET_R14_LH2`,
      `https://${'a'.repeat(2050)}%2Ewww%2Exiaohongshu%2Ecom/explore/${id}`,
    ],
    [
      `https://${'a'.repeat(2050)}%2Eexample.com/page?xsec_token=KEEP_R14_LONGNX`,
      `https://${'a'.repeat(2050)}%2Eexample.com/page?xsec_token=KEEP_R14_LONGNX`,
    ],
    [
      `https://${'é'.repeat(1000)}!.example.com/page?xsec_token=KEEP_R14_BANG`,
      `https://${'é'.repeat(1000)}!.example.com/page?xsec_token=KEEP_R14_BANG`,
    ],
    [
      'https://[é].example.com/page?xsec_token=KEEP_R14_BRACKET',
      'https://[é].example.com/page?xsec_token=KEEP_R14_BRACKET',
    ],
    [
      `https：//www，xiaohongshu，com/explore/${id}?xsec_token=KEEP_R14_FWCOMMA`,
      `https：//www，xiaohongshu，com/explore/${id}?xsec_token=KEEP_R14_FWCOMMA`,
    ],
    [
      `${clean}。www.example.com/path?xsec_token=KEEP_R14_SECOND`,
      `${clean}。www.example.com/path?xsec_token=KEEP_R14_SECOND`,
    ],
    [
      `${clean}；www.example.com/path?utm_source=keep_r14_semicolon`,
      `${clean}；www.example.com/path?utm_source=keep_r14_semicolon`,
    ],
    [
      `keep ${clean}?${deep('xsec_token', 3000)}=SECRET_R14_DEEP&foo=1 tail`,
      `keep ${clean}?foo=1 tail`,
    ],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  for (const count of [338, 340, 342, 350, 400, 800]) {
    const line = Array.from(
      { length: count },
      (_, i) => `${clean}：f?xsec_token=SECRET_R14_M${i}&foo=1`,
    ).join(' ');
    const out = scrubXhsUrlText(line);
    expect(out).not.toContain('SECRET_');
    expect(out.split(`${clean}：f?foo=1`).length - 1).toBe(count);
    expect(scrubXhsUrlText(out)).toBe(out);
  }
  for (const count of [340, 350, 400]) {
    const line = Array.from(
      { length: count },
      (_, i) =>
        `https://www.xiaohongshu.com/：?xsec_token=SECRET_R14_S${i}&foo=1`,
    ).join(' ');
    const out = scrubXhsUrlText(line);
    expect(out).not.toContain('SECRET_');
    expect(out.split('https://www.xiaohongshu.com/：?foo=1').length - 1).toBe(count);
    expect(scrubXhsUrlText(out)).toBe(out);
  }
});

it('scrubXhsUrlText round15 内嵌当前 URL 上下文/裸 XHS 第二 URL/CSS fallback/长 host 端口/IDN 保留 parity', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const deep = (value: string, layers: number): string => {
    let out = '';
    for (const byte of new TextEncoder().encode(value)) {
      out += '%';
      for (let i = 1; i < layers; i += 1) out += '25';
      out += byte.toString(16).toUpperCase().padStart(2, '0');
    }
    return out;
  };
  const longHost = `${'a'.repeat(2050)}%2Exiaohongshu.com%3A443`;
  const cases: Array<[string, string]> = [
    [`${clean}/x?foo=：https://example.com&xsec_token=SECRET_R15_QB1`, `${clean}/x?foo=：https://example.com`],
    [`${clean}?foo=：https://example.com&xsec_token=SECRET_R15_QB2`, `${clean}?foo=：https://example.com`],
    [`${clean}?foo=：www.example.com&xsec_token=SECRET_R15_QB3`, `${clean}?foo=：www.example.com`],
    [`${clean}：https://example.com?xsec_token=SECRET_R15_QB4`, `${clean}：https://example.com`],
    [`${clean}：https://example.com&xsec_token=SECRET_R15_QB5`, `${clean}：https://example.com`],
    [`${clean}：www.example.com?xsec_token=SECRET_R15_QB6`, `${clean}：www.example.com`],
    [`${clean}：ｈｔｔｐｓ：／／example.com?xsec_token=SECRET_R15_QB7`, `${clean}：ｈｔｔｐｓ：／／example.com`],
    [`${clean}：https&#58;//example.com?xsec_token=SECRET_R15_QB8`, `${clean}：https&#58;//example.com`],
    [`${clean}：https%3A%2F%2Fexample.com?xsec_token=SECRET_R15_QB9`, `${clean}：https%3A%2F%2Fexample.com`],
    [`${clean}?foo=：https://example.com &xsec_token=SECRET_R15_QB10`, `${clean}?foo=：https://example.com `],
    [`${clean}?foo=：https://example.com，xsec_token=SECRET_R15_QB11`, `${clean}?foo=：https://example.com，`],
    [`${clean}?foo=：https://example.com#xsec_token=SECRET_R15_QB12`, `${clean}?foo=：https://example.com`],
    [`https://${longHost}/explore/${id}?xsec_token=SECRET_R15_LPP`, `https://${longHost}/explore/${id}`],
    [
      `https://${'a'.repeat(2050)}%2Eexample.com%3A443/page?xsec_token=KEEP_R15_LONGNX`,
      `https://${'a'.repeat(2050)}%2Eexample.com%3A443/page?xsec_token=KEEP_R15_LONGNX`,
    ],
    [`${clean}。例え.com/path?xsec_token=KEEP_R15_IDN`, `${clean}。例え.com/path?xsec_token=KEEP_R15_IDN`],
    [`${clean}。localhost/path?xsec_token=KEEP_R15_LOCAL`, `${clean}。localhost/path?xsec_token=KEEP_R15_LOCAL`],
    [`${clean}。小红书.com/path?xsec_token=KEEP_R15_CJK`, `${clean}。小红书.com/path?xsec_token=KEEP_R15_CJK`],
    [`${clean}。intranet/path?xsec_token=KEEP_R15_INTRANET`, `${clean}。intranet/path?xsec_token=KEEP_R15_INTRANET`],
    [
      `${clean}。www.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R15_QD1`,
      `${clean}。www.xiaohongshu.com/explore/${id}`,
    ],
    [
      `${clean}。ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/${id}?xsec_token=SECRET_R15_QD2`,
      `${clean}。ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/${id}`,
    ],
    [`${clean}\\3f xsec_token=SECRET_R15_C1&foo=1`, `${clean}\\3f foo=1`],
    [`${clean}\\00003f xsec_token=SECRET_R15_C2&foo=1`, `${clean}\\00003f foo=1`],
    [`${clean}\\00003fxsec_token=SECRET_R15_C3&foo=1`, `${clean}\\00003ffoo=1`],
    [`${clean}\\25 3F xsec_token=SECRET_R15_C4&foo=1`, `${clean}\\25 3F foo=1`],
    [
      `https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f ${id}\\3f xsec_token=SECRET_R15_C5&foo=1`,
      `https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f ${id}\\3f foo=1`,
    ],
    [`${clean}\\3a xsec_token=SECRET_R15_C6&foo=1`, `${clean}\\3a &foo=1`],
    [`${clean}\\u003fxsec_token=SECRET_R15_C7&foo=1`, `${clean}\\u003ffoo=1`],
    [`${clean}?foo=1\\u0026xsec_token=SECRET_R15_C8`, `${clean}?foo=1`],
    [`${clean}%EF%BC%9Fxsec_token=SECRET_R15_C9&foo=1`, `${clean}%EF%BC%9Ffoo=1`],
    [`${clean}%EF%BC%9Fxsec_token%EF%BC%9DSECRET_R15_C10&foo=1`, `${clean}%EF%BC%9Ffoo=1`],
    [
      `background\\3a url(${clean}\\3f xsec_token=SECRET_R15_C11&foo=1)`,
      `background\\3a url(${clean}\\3f foo=1)`,
    ],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  const fallbackForms = [
    `${clean}\\3f xsec_token=SECRET_R15_FB1&foo=1`,
    `${clean}\\00003f xsec_token=SECRET_R15_FB2&foo=1`,
    `${clean}\\00003fxsec_token=SECRET_R15_FB3&foo=1`,
    `${clean}\\25 3F xsec_token=SECRET_R15_FB4&foo=1`,
    `https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f ${id}\\3f xsec_token=SECRET_R15_FB5&foo=1`,
    `${clean}\\3a xsec_token=SECRET_R15_FB6&foo=1`,
    `${clean}\\u003fxsec_token=SECRET_R15_FB7&foo=1`,
    `${clean}?foo=1\\u0026xsec_token=SECRET_R15_FB8`,
    `${clean}%EF%BC%9Fxsec_token=SECRET_R15_FB9&foo=1`,
    `${clean}%EF%BC%9Fxsec_token%EF%BC%9DSECRET_R15_FB10&foo=1`,
    `background\\3a url(${clean}\\3f xsec_token=SECRET_R15_FB11&foo=1)`,
  ];
  const fallbackLine = `keep https://example.com/page?${deep('xsec_token', 3000)}=KEEP_R15_OVER ${fallbackForms.join(' ')}`;
  const fallbackOut = scrubXhsUrlText(fallbackLine);
  expect(fallbackOut).toContain('KEEP_R15_OVER');
  expect(fallbackOut).toContain('foo=1');
  expect(fallbackOut.toLowerCase()).not.toContain('secret_r15_');
}, 20000);

it('scrubXhsUrlText round16 深层 fallback 收敛与 fail-closed/第二非 XHS 标点/IDN 单标签 parity', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const deep = (value: string, layers: number): string => {
    let out = '';
    for (const byte of new TextEncoder().encode(value)) {
      out += '%';
      for (let i = 1; i < layers; i += 1) out += '25';
      out += byte.toString(16).toUpperCase().padStart(2, '0');
    }
    return out;
  };
  const fullwidth = (value: string): string =>
    Array.from(value)
      .map((c) => {
        const cp = c.codePointAt(0)!;
        return cp >= 0x21 && cp <= 0x7e ? String.fromCodePoint(cp + 0xfee0) : c;
      })
      .join('');
  const cases: Array<[string, string]> = [
    [
      `${clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_QNX`,
      `${clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_QNX`,
    ],
    [
      `${clean}?foo=1，请点击?foo=1&utm_source=keep_R16_PROSE`,
      `${clean}?foo=1，请点击?foo=1&utm_source=keep_R16_PROSE`,
    ],
    [
      `${clean}?foo=1。https://www.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R16_QX`,
      `${clean}?foo=1。https://www.xiaohongshu.com/explore/${id}`,
    ],
    [
      `${clean}#frag。https://example.com/path?xsec_token=KEEP_R16_FRAG`,
      `${clean}#frag。https://example.com/path?xsec_token=KEEP_R16_FRAG`,
    ],
    [
      `${clean}#frag；https://www.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R16_FRAGX`,
      `${clean}#frag；https://www.xiaohongshu.com/explore/${id}`,
    ],
    [
      `${clean}。https://example.com/path?xsec_token=KEEP_R16_PATH`,
      `${clean}。https://example.com/path?xsec_token=KEEP_R16_PATH`,
    ],
    [
      `${clean}?foo=：https://example.com&utm_source=keep_R16_QE&xsec_token=SECRET_R16_QE`,
      `${clean}?foo=：https://example.com&utm_source=keep_R16_QE`,
    ],
    [
      `${clean}?utm_source=keep_R16_QB&foo=https://example.com&xsec_token=SECRET_R16_QB`,
      `${clean}?utm_source=keep_R16_QB&foo=https://example.com`,
    ],
    [
      `${clean}：https://example.com&utm_source=keep_R16_PE`,
      `${clean}：https://example.com&utm_source=keep_R16_PE`,
    ],
    [
      `${clean}： foo https://example.com?xsec_token=KEEP_R16_PC1`,
      `${clean}： foo https://example.com?xsec_token=KEEP_R16_PC1`,
    ],
    [
      `${clean}： foo https://www.xiaohongshu.com/explore/${id}?xsec_token=SECRET_R16_PC2`,
      `${clean}： foo https://www.xiaohongshu.com/explore/${id}`,
    ],
    [
      `${clean}。例え.中国/path?xsec_token=KEEP_R16_CN`,
      `${clean}。例え.中国/path?xsec_token=KEEP_R16_CN`,
    ],
    [
      `${clean}。例子.公司/path?xsec_token=KEEP_R16_CO`,
      `${clean}。例子.公司/path?xsec_token=KEEP_R16_CO`,
    ],
    [
      `${clean}。测试.网络/path?xsec_token=KEEP_R16_NET`,
      `${clean}。测试.网络/path?xsec_token=KEEP_R16_NET`,
    ],
    [
      `${clean}。www.中国/path?xsec_token=KEEP_R16_WWW_CN`,
      `${clean}。www.中国/path?xsec_token=KEEP_R16_WWW_CN`,
    ],
    [
      `${clean}。foo.中国/path?xsec_token=KEEP_R16_SLD_CN`,
      `${clean}。foo.中国/path?xsec_token=KEEP_R16_SLD_CN`,
    ],
    [
      `${clean}。münchen.de/path?xsec_token=KEEP_R16_DE`,
      `${clean}。münchen.de/path?xsec_token=KEEP_R16_DE`,
    ],
    [
      `${clean}。测试.网络/path?utm_source=keep_R16_IDN_UTM`,
      `${clean}。测试.网络/path?utm_source=keep_R16_IDN_UTM`,
    ],
    [
      `${clean}。localhost?xsec_token=KEEP_R16_LOCALQ`,
      `${clean}。localhost?xsec_token=KEEP_R16_LOCALQ`,
    ],
    [
      `${clean}。localhost?foo=1&xsec_token=KEEP_R16_LOCALQ2`,
      `${clean}。localhost?foo=1&xsec_token=KEEP_R16_LOCALQ2`,
    ],
    [
      `${clean}。intranet?xsec_token=KEEP_R16_INTRANETQ`,
      `${clean}。intranet?xsec_token=KEEP_R16_INTRANETQ`,
    ],
    [
      `${clean}。localhost/path?xsec_token=KEEP_R16_LOCALPATH`,
      `${clean}。localhost/path?xsec_token=KEEP_R16_LOCALPATH`,
    ],
    [
      `${clean}。请点击?foo=1&utm_source=keep_R16_PATH_PROSE`,
      `${clean}。请点击?foo=1&utm_source=keep_R16_PATH_PROSE`,
    ],
    [
      `${clean}?foo=1。请点击?foo=1&xsec_token=SECRET_R16_PROSE_TOKEN`,
      `${clean}?foo=1。请点击?foo=1`,
    ],
  ];
  for (const [input, expected] of cases) {
    const out = scrubXhsUrlText(input);
    expect(out, input).toBe(expected);
    expect(out.toLowerCase(), input).not.toContain('secret_r16_');
    expect(scrubXhsUrlText(out), `idempotent ${out}`).toBe(out);
  }
  const fooOut = scrubXhsUrlText(`${clean}。foo?xsec_token=SECRET_R16_FOO`);
  expect(fooOut.toLowerCase()).not.toContain('secret_r16_foo');

  const fallbackForms: string[] = [];
  for (const layers of [12, 13, 14, 20, 50, 100]) {
    fallbackForms.push(`${clean}${deep(`?xsec_token=SECRET_R16_PCT${layers}`, layers)}`);
    fallbackForms.push(
      `${clean}${deep(fullwidth(`?xsec_token=SECRET_R16_FW${layers}`), layers)}`,
    );
  }
  for (const layers of [13, 14, 20, 50, 100]) {
    fallbackForms.push(
      `${clean}${deep('?', layers)}xsec_token${deep('=', layers)}SECRET_R16_MIX${layers}`,
    );
    fallbackForms.push(
      `${clean}${'&amp;'.repeat(layers)}#63;xsec_token=SECRET_R16_ENT${layers}&foo=1`,
    );
  }
  fallbackForms.push(`${clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_FB_QNX`);
  fallbackForms.push(`${clean}?foo=1。请点击?foo=1&utm_source=keep_R16_FB_UTM`);
  fallbackForms.push(`${clean}。例え.中国/path?xsec_token=KEEP_R16_FB_IDN`);
  fallbackForms.push(`${clean}。localhost?xsec_token=KEEP_R16_FB_LOCAL`);
  fallbackForms.push(`${clean}： foo https://example.com?xsec_token=KEEP_R16_FB_PC1`);
  const fallbackLine = `https://example.com/page?${deep('xsec_token', 3000)}=KEEP_R16_OVER ${fallbackForms.join(' ')}`;
  const fallbackOut = scrubXhsUrlText(fallbackLine);
  expect(fallbackOut.toLowerCase()).not.toContain('secret_r16_');
  for (const keep of [
    'KEEP_R16_OVER',
    'KEEP_R16_FB_QNX',
    'keep_R16_FB_UTM',
    'KEEP_R16_FB_IDN',
    'KEEP_R16_FB_LOCAL',
    'KEEP_R16_FB_PC1',
  ]) {
    expect(fallbackOut, keep).toContain(keep);
  }
  expect(fallbackOut.split(clean).length - 1).toBe(fallbackForms.length);

  const hardForm = `${clean}${deep('?xsec_token=', 13)}SECRET_R16_HARD${'Z'.repeat(33000)}`;
  const hardLine = `KEEP_R16_FC_BEFORE ${hardForm} ${clean}\\3f xsec_token=SECRET_R16_FC_AFTER&foo=1`;
  const hardOut = scrubXhsUrlText(hardLine);
  expect(hardOut).toContain('KEEP_R16_FC_BEFORE');
  expect(hardOut).toContain('foo=1');
  expect(hardOut.toLowerCase()).not.toContain('secret_r16_');
}, 40000);


describe('scrubXhsUrlText round17', () => {
  const id = '6b2a736d000000000902d745';
  const clean = `https://www.xiaohongshu.com/explore/${id}`;
  const deep = (value: string, layers: number): string => {
    let out = '';
    for (const byte of new TextEncoder().encode(value)) {
      out += '%';
      for (let i = 1; i < layers; i += 1) out += '25';
      out += byte.toString(16).toUpperCase().padStart(2, '0');
    }
    return out;
  };
  const fillTo = (base: string, targetBytes: number, pad: string): string => {
    let out = base;
    const size = (s: string): number => new TextEncoder().encode(s).length;
    while (size(out) + size(pad) <= targetBytes) out += pad;
    while (size(out) < targetBytes) out += 'a';
    expect(size(out)).toBe(targetBytes);
    return out;
  };

  const prefix = `https://example.com/page?${deep('xsec_token', 3000)}=KEEP_R17_OVER`;
  const makeChunk = (name: string, layers: number, target: number, pad: string): string =>
    fillTo(
      deep(`${clean}?foo=1&xsec_token=SECRET_R17_${name}&bar=1`, layers),
      target,
      pad,
    );

  it('处理全角标点并保留合法 host 和参数', () => {
    for (const punct of ['。', '！', '）']) {
      for (const key of ['xsec_token', 'xsec_source']) {
        const direct = `${clean}?foo=1${punct}${key}=SECRET_R17_Q`;
        expect(scrubXhsUrlText(direct), direct).toBe(`${clean}?foo=1${punct}`);
        const prefixed = `${clean}?foo=1${punct}注意${key}=SECRET_R17_Q2`;
        expect(scrubXhsUrlText(prefixed), prefixed).toBe(`${clean}?foo=1${punct}注意`);
        const assigned = `${clean}?foo=1${punct}a=${key}=SECRET_R17_Q3`;
        expect(scrubXhsUrlText(assigned), assigned).toBe(`${clean}?foo=1${punct}a=`);
      }
    }
    expect(scrubXhsUrlText(`${clean}?foo=1。xsec_token=SECRET_R17_Q4&bar=1`)).toBe(
      `${clean}?foo=1。&bar=1`,
    );
    expect(scrubXhsUrlText(`${clean}/x?foo=1。xsec_token=SECRET_R17_Q5`)).toBe(
      `${clean}/x?foo=1。`,
    );
    const frag = scrubXhsUrlText(`${clean}#x?foo=1。xsec_token=SECRET_R17_Q6`);
    expect(frag).not.toContain('SECRET_R17');
    expect(frag).toContain('#x?foo=1。');

    for (const word of ['test', 'notes', 'abcd', 'foo1']) {
      expect(scrubXhsUrlText(`${clean}。${word}?xsec_token=SECRET_R17_W`)).toBe(
        `${clean}。${word}`,
      );
      expect(scrubXhsUrlText(`${clean}?foo=1。${word}?xsec_token=SECRET_R17_WQ`)).toBe(
        `${clean}?foo=1。${word}`,
      );
    }
    expect(scrubXhsUrlText(`${clean}。请看example.com?xsec_token=SECRET_R17_CN`)).toBe(
      `${clean}。请看example.com`,
    );
    for (const keepInput of [
      `${clean}。localhost?xsec_token=KEEP_R17_LOCAL`,
      `${clean}。intranet?xsec_token=KEEP_R17_INTRANET`,
      `${clean}。例え.中国?xsec_token=KEEP_R17_IDN`,
      `${clean}。foo/path?xsec_token=KEEP_R17_SLASH`,
      `${clean}。https://example.com/path?xsec_token=KEEP_R17_QNX`,
      `${clean}： https://example.com?xsec_token=SECRET_R17_QC7`,
    ]) {
      expect(scrubXhsUrlText(keepInput), keepInput).toBe(keepInput);
    }
  });

  it('触发回退后保留相邻普通链接', () => {
    const smallLine = `KEEP_R17_FB_BEFORE ${clean}?foo=1。xsec_token=SECRET_R17_FB1 ${clean}?foo=1！xsec_source=SECRET_R17_FB2 ${clean}。test?xsec_token=SECRET_R17_FB3 ${clean}?foo=1。https://example.com/path?xsec_token=KEEP_R17_FB_QNX`;
    const smallOut = scrubXhsUrlText(smallLine);
    expect(smallOut).not.toContain('SECRET_R17');
    expect(smallOut).toContain('?foo=1。');
    expect(smallOut).toContain('?foo=1！');
    expect(smallOut).toContain('KEEP_R17_FB_QNX');
    expect(smallOut).toContain('。test');
  }, 90000);

  const singleCases: Array<[string, () => string]> = [
    ['B32769', () => makeChunk('B32769', 50, 32769, 'a')],
    ['SMALL129', () => makeChunk('SMALL129', 129, 32000, '7')],
    ['LARGE13', () => makeChunk('LARGE13', 13, 32769, 'a')],
    [
      'LIT',
      () => fillTo(`${deep(`${clean}?xsec_token=`, 13)}SECRET_R17_LIT`, 32769, 'a'),
    ],
    ['MIX', () => fillTo(deep(`${clean}?foo=1&注意xsec_token＝SECRET_R17_MIX`, 129), 32000, '中')],
  ];
  it.each(singleCases)('分别清除分块中的敏感内容（%s）', (name, makeCase) => {
    const out = scrubXhsUrlText(`${prefix} ${makeCase()}`);
    expect(out, name).toBe(`${prefix} `);
  }, 90000);

  it('清理全角分块并保持重复清理结果一致', () => {
    const fwChunk = makeChunk('FW32768', 50, 32768, '中');
    const fwOut = scrubXhsUrlText(`${prefix} ${fwChunk}`);
    expect(fwOut.startsWith(prefix)).toBe(true);
    expect(fwOut).not.toContain('SECRET_R17');
    let peeled = fwOut;
    for (let i = 0; i < 80; i += 1) {
      const next = r17PercentDecodeOnce(peeled);
      if (next === peeled) break;
      peeled = next;
    }
    expect(peeled).not.toContain('SECRET_R17');
    expect(scrubXhsUrlText(fwOut)).toBe(fwOut);
  }, 90000);

  it('清理多个分块并保留中间与尾部原文', () => {
    const multiLine = `${prefix} ${makeChunk('MULTI_A', 129, 32000, 'a')} SAFE_R17_MID ${makeChunk('MULTI_B', 130, 32769, '7')} TAIL_R17_END`;
    const multiOut = scrubXhsUrlText(multiLine);
    expect(multiOut).not.toContain('SECRET_R17');
    expect(multiOut).toContain('KEEP_R17_OVER');
    expect(multiOut).toContain('SAFE_R17_MID');
    expect(multiOut).toContain('TAIL_R17_END');
  }, 90000);
});

function r17PercentDecodeOnce(input: string): string {
  const bytes = new TextEncoder().encode(input);
  const out: number[] = [];
  const nib = (b: number): number | null => {
    if (b >= 48 && b <= 57) return b - 48;
    if (b >= 65 && b <= 70) return b - 55;
    if (b >= 97 && b <= 102) return b - 87;
    return null;
  };
  for (let i = 0; i < bytes.length; ) {
    if (bytes[i] === 37 && i + 2 < bytes.length) {
      const h = nib(bytes[i + 1]!);
      const l = nib(bytes[i + 2]!);
      if (h !== null && l !== null) {
        out.push((h << 4) | l);
        i += 3;
        continue;
      }
    }
    out.push(bytes[i]!);
    i += 1;
  }
  return new TextDecoder().decode(new Uint8Array(out));
}

}, 20000);
