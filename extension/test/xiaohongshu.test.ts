// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  noteFromMainWorld,
  parseXhsNote,
  upgradeXiaohongshuImageUrl,
  xhsNoteId,
  xiaohongshuSiteAdapter,
} from '../src/lib/sites/xiaohongshu';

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
    expect(note?.desc).toContain('#露营');
    expect(note?.desc).not.toContain('[话题]#');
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
