// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { weiboFallbackUrls } from '../src/lib/imageFetch';
import { findAdapter } from '../src/lib/sites/registry';
import {
  cleanWeiboUrl,
  isWeiboAvatarUrl,
  isWeiboUiImageUrl,
  parseWeiboPost,
  upgradeWeiboImageUrl,
  weiboDate,
  weiboDetailUrl,
  weiboImageUrl,
  weiboSiteAdapter,
} from '../src/lib/sites/weibo';

const MOBILE_URL = 'https://m.weibo.cn/detail/5012345678901234';
const DESKTOP_URL = 'https://weibo.com/1234567890/Oabc123xyz';

function mobileFixture(): string {
  return `
    <div class="card m-panel card9">
      <div class="weibo-top">
        <span class="m-text-cut">示例博主的微博</span>
        <div class="m-detail-header"><span class="time">2024-05-01 12:00</span></div>
      </div>
      <div class="weibo-text">今天拍的照片<br>第二段文案</div>
      <div class="m-img-box">
        <img src="https://wx1.sinaimg.cn/orj360/abc001.jpg">
        <img src="https://wx2.sinaimg.cn/mw690/abc002.jpg">
        <img src="data:image/svg+xml;base64,AAAA" data-src="//wx2.sinaimg.cn/orj360/abc003.jpg" alt="懒加载图">
        <img src="https://tva1.sinaimg.cn/crop.0.0.180.180.180/avatar.jpg">
      </div>
      <div class="m-detail-ft">赞 转发 评论</div>
      <div class="card-comment">评论内容 <img src="https://wx3.sinaimg.cn/orj360/comment.jpg"></div>
      <div class="card-comment">推荐 <img src="https://wx3.sinaimg.cn/orj360/recommend.jpg"></div>
    </div>`;
}

describe('微博适配', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '<title>示例博主的微博 - 微博</title>';
  });

  it('只接管单条微博详情页，列表与主页回退通用路径', () => {
    expect(weiboDetailUrl(MOBILE_URL)).toBe(true);
    expect(weiboDetailUrl(DESKTOP_URL)).toBe(true);
    expect(weiboDetailUrl('https://m.weibo.cn/status/5012345678901234')).toBe(true);
    expect(weiboDetailUrl('https://weibo.com/detail/5012345678901234')).toBe(true);
    expect(weiboDetailUrl('https://weibo.com/')).toBe(false);
    expect(weiboDetailUrl('https://weibo.com/u/1234567890')).toBe(false);
    expect(findAdapter(MOBILE_URL)?.id).toBe('weibo');
    expect(findAdapter(DESKTOP_URL)?.id).toBe('weibo');
    expect(findAdapter('https://weibo.com/u/1234567890')).toBeNull();
    expect(findAdapter('https://evil-weibo.com/detail/1')).toBeNull();
  });

  it('图床升级到 orj 原图，large/original 保持不动，头像主机识别正确', () => {
    expect(upgradeWeiboImageUrl('//wx1.sinaimg.cn/orj360/abc.jpg')).toBe(
      'https://wx1.sinaimg.cn/orj/abc.jpg',
    );
    expect(upgradeWeiboImageUrl('https://wx2.sinaimg.cn/mw690/abc.jpg')).toBe(
      'https://wx2.sinaimg.cn/orj/abc.jpg',
    );
    expect(upgradeWeiboImageUrl('https://wx2.sinaimg.cn/thumbnail/abc.jpg')).toBe(
      'https://wx2.sinaimg.cn/orj/abc.jpg',
    );
    expect(upgradeWeiboImageUrl('https://wx2.sinaimg.cn/large/abc.jpg')).toBe(
      'https://wx2.sinaimg.cn/large/abc.jpg',
    );
    expect(upgradeWeiboImageUrl('https://cdn.example.com/orj360/x.jpg')).toBe(
      'https://cdn.example.com/orj360/x.jpg',
    );
    expect(isWeiboAvatarUrl('https://tva1.sinaimg.cn/crop.0.0.180.180.180/a.jpg')).toBe(true);
    expect(isWeiboAvatarUrl('https://tvax2.sinaimg.cn/a.jpg')).toBe(true);
    expect(isWeiboAvatarUrl('https://wx1.sinaimg.cn/orj/abc.jpg')).toBe(false);
    // orj 原图失败后由桥抓取层退回 large
    expect(weiboFallbackUrls('https://wx1.sinaimg.cn/orj/abc.jpg')).toEqual([
      'https://wx1.sinaimg.cn/large/abc.jpg',
    ]);
    expect(weiboFallbackUrls('https://wx1.sinaimg.cn/large/abc.jpg')).toEqual([]);
    expect(weiboFallbackUrls('https://cdn.example.com/orj/abc.jpg')).toEqual([]);
  });

  it('m.weibo.cn 图集：取 orj 原图并排除头像/评论/推荐区', async () => {
    document.body.innerHTML = mobileFixture();
    const post = parseWeiboPost(document, MOBILE_URL);
    expect(post?.kind).toBe('post');
    expect(post?.author).toBe('示例博主');
    expect(post?.authorAvatarUrl).toBe(
      'https://tva1.sinaimg.cn/crop.0.0.180.180.180/avatar.jpg',
    );
    expect(post?.publishedAt).toBe('2024-05-01');
    expect(post?.text).toContain('今天拍的照片');
    expect(post?.text).toContain('第二段文案');
    expect(post?.images).toEqual([
      'https://wx1.sinaimg.cn/orj/abc001.jpg',
      'https://wx2.sinaimg.cn/orj/abc002.jpg',
      'https://wx2.sinaimg.cn/orj/abc003.jpg',
    ]);

    const result = await weiboSiteAdapter.extractArticle(document, window, MOBILE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('https://wx1.sinaimg.cn/orj/abc001.jpg');
    expect(result.article.markdown).toContain('https://wx2.sinaimg.cn/orj/abc002.jpg');
    // 懒加载图：src 是 data: 占位时要从 data-src 取真实地址（旧行为会整张丢失）
    expect(result.article.markdown).toContain('https://wx2.sinaimg.cn/orj/abc003.jpg');
    expect(result.article.markdown).not.toContain('data:image/svg');
    // 旧行为：缩略尺寸原样落盘；新行为必须拿到 orj 原图
    expect(result.article.markdown).not.toContain('orj360');
    expect(result.article.markdown).not.toContain('mw690');
    expect(result.article.markdown).not.toContain('avatar');
    expect(result.article.markdown).not.toContain('comment.jpg');
    expect(result.article.snapshotHtml).toContain('https://wx1.sinaimg.cn/orj/abc001.jpg');
    expect(result.article.snapshotHtml).toContain('https://wx2.sinaimg.cn/orj/abc003.jpg');
    expect(result.article.snapshotHtml).not.toContain('m-detail-ft');
    expect(result.article.snapshotHtml).not.toContain('评论内容');

    const collected = await weiboSiteAdapter.collectImages?.(document, window, MOBILE_URL, {});
    expect(collected?.images.map((img) => img.url)).toHaveLength(3);
    const probe = weiboSiteAdapter.probe(document, MOBILE_URL);
    expect(probe?.imageCountHint).toBe(3);
  });

  it('视频帖原位输出 <video> 标签，快照换封面卡不留播放器', async () => {
    document.body.innerHTML = `
      <div class="card9">
        <div class="weibo-top"><span class="m-text-cut">视频博主</span></div>
        <div class="weibo-text">视频文案仍然保留</div>
        <div style="padding-bottom: 56.25%"><div class="m-video"><img src="https://wx1.sinaimg.cn/large/video-cover.jpg"></div></div>
        <img src="https://wx1.sinaimg.cn/large/photo.jpg">
        <video poster="https://wx1.sinaimg.cn/large/video-poster.jpg"></video>
      </div>`;
    const post = parseWeiboPost(document, MOBILE_URL);
    expect(post?.kind).toBe('video');
    expect(post?.images).toEqual(['https://wx1.sinaimg.cn/large/photo.jpg']);
    expect(post?.videos).toHaveLength(1);
    expect(post?.videos[0]?.poster).toBe('https://wx1.sinaimg.cn/large/video-poster.jpg');
    const result = await weiboSiteAdapter.extractArticle(document, window, MOBILE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('视频文案仍然保留');
    expect(result.article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://wx1.sinaimg.cn/large/video-poster.jpg"></video>',
    );
    expect(result.article.inlineImages).toContain('https://wx1.sinaimg.cn/large/photo.jpg');
    expect(result.article.inlineImages).toContain('https://wx1.sinaimg.cn/large/video-poster.jpg');
    expect(result.article.snapshotHtml ?? '').toContain('data-fullfold-video="1"');
    expect(result.article.snapshotHtml ?? '').toContain('video-poster.jpg');
    expect(result.article.snapshotHtml ?? '').not.toContain('<video');
    expect(result.article.snapshotHtml ?? '').not.toContain('padding-bottom: 56.25%');
  });

  it('桌面端 weibo.com 详情页：正文与 large 原图可用', async () => {
    document.body.innerHTML = `
      <article>
        <div class="wbpro-feed-content">桌面端微博正文，图文混排。</div>
        <div class="picture"><img src="https://wx1.sinaimg.cn/large/desk001.jpg"></div>
      </article>`;
    const post = parseWeiboPost(document, DESKTOP_URL);
    expect(post?.text).toBe('桌面端微博正文，图文混排。');
    expect(post?.images).toEqual(['https://wx1.sinaimg.cn/large/desk001.jpg']);
    const result = await weiboSiteAdapter.extractArticle(document, window, DESKTOP_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.sourceUrl).toBe(DESKTOP_URL);
  });

  it('单图工具函数：日期/URL 清洗/非法来源', () => {
    expect(weiboDate('2024-05-01 12:00')).toBe('2024-05-01');
    // 「今天」必须记本地日期：用假时钟固定在本地 00:30，非 UTC 时区下 UTC 日期必然不同，
    // 旧实现（toISOString）会把日期串成前一天/后一天，这个断言能真实区分新旧行为。
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date(2024, 5, 15, 0, 30, 0));
      expect(weiboDate('今天 12:00')).toBe('2024-06-15');
      expect(weiboDate('6月15日 12:00')).toBe('2024-06-15');
    } finally {
      vi.useRealTimers();
    }
    expect(weiboDate('昨天')).toBeNull();
    expect(cleanWeiboUrl(`${MOBILE_URL}?jumpfrom=weibocom&luicode=10000011`)).toBe(MOBILE_URL);
    document.body.innerHTML = mobileFixture();
    const outside = document.querySelector('.card-comment img');
    // 底层取图函数只认图床/头像规则；评论区的排除由 scope 级过滤负责（上面用例已断言）。
    expect(weiboImageUrl(outside!, 'https://m.weibo.cn/')).toBe(
      'https://wx3.sinaimg.cn/orj/comment.jpg',
    );
    const avatar = document.querySelector('.m-img-box img[src*="tva1"]');
    expect(weiboImageUrl(avatar!, 'https://m.weibo.cn/')).toBeNull();
  });
});

describe('微博视频只认主帖作用域', () => {
  it('评论区 / 推荐流里的视频绝不进入正文与载荷', async () => {
    document.body.innerHTML = `
      <div class="card9">
        <div class="weibo-top"><span class="m-text-cut">主帖作者</span></div>
        <div class="weibo-text">主帖文字</div>
        <div class="card-comment"><div class="m-video"><img src="https://wx1.sinaimg.cn/large/comment-cover.jpg"></div></div>
        <div class="card-comment"><video poster="https://wx1.sinaimg.cn/large/comment-poster.jpg"></video></div>
      </div>`;
    const post = parseWeiboPost(document, MOBILE_URL);
    expect(post?.videos).toHaveLength(0);
    const result = await weiboSiteAdapter.extractArticle(document, window, MOBILE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).not.toContain('<video');
    expect(result.article.videos ?? []).toHaveLength(0);
  });

  it('纯视频帖（无文字、无配图）仍识别为视频帖，快照保留 weibo CDN 封面不被洗掉', async () => {
    document.body.innerHTML = `
      <div class="card9">
        <div class="weibo-top"><span class="m-text-cut">视频博主</span><span class="time">2024-05-01 12:00</span></div>
        <div class="m-video"><span class="m-video-time">00:12</span>
          <video src="https://f.video.weibocdn.com/o0/abc.mp4" poster="https://video.weibo.com/media/cover.jpg"></video>
        </div>
      </div>`;
    const post = parseWeiboPost(document, MOBILE_URL);
    expect(post).not.toBeNull();
    expect(post?.text).toBe('');
    expect(post?.images).toEqual([]);
    expect(post?.videos).toHaveLength(1);
    expect(post?.videos[0]?.poster).toBe('https://video.weibo.com/media/cover.jpg');

    // 旧代码把「无文字 + 无配图」当没加载完，probe 不给视频帖档位。
    const probe = weiboSiteAdapter.probe(document, MOBILE_URL);
    expect(probe?.pageKind).toBe('video');
    expect(probe?.description ?? '').not.toContain('还没读取到');

    const result = await weiboSiteAdapter.extractArticle(document, window, MOBILE_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-video="1"');
    // 旧代码：weiboImageUrl 只认 sinaimg 图床，非 sinaimg 封面会被图集清洗整张移除。
    expect(snapshot).toContain('https://video.weibo.com/media/cover.jpg');
    expect(result.article.markdown).toContain(
      '<video data-ff-id="v1" poster="https://video.weibo.com/media/cover.jpg"></video>',
    );
  });
});

describe('微博移动端真页回归（图标/视频卡/短日期）', () => {
  const VIDEO_CARD_HTML = `
    <div class="card m-panel card9">
      <div class="weibo-top">
        <span class="m-text-cut">alice</span>
        <span class="time">12-18 22:41</span>
      </div>
      <div class="weibo-text">视频文案
        <img class="m-icon vipicon" src="https://h5.sinaimg.cn/upload/108/1866/2022/11/02/svip_4.png">
        <span class="url-icon"><img src="https://h5.sinaimg.cn/upload/2015/09/25/3/timeline_card_small_video_default.png"></span>
      </div>
      <div class="card-video type-video">
        <div class="mwb-video mwbv-play mwbv-info">
          <div class="m-img-box"><img src="https://wx3.sinaimg.cn/orj480/poster.jpg"></div>
          <button class="mwbv-play-button"><span class="mwbv-icon"></span></button>
        </div>
      </div>
    </div>`;

  it('静态 UI 主机与图标类图片不是正文图片', () => {
    expect(isWeiboUiImageUrl('https://h5.sinaimg.cn/upload/108/vip.png')).toBe(true);
    expect(isWeiboUiImageUrl('https://wx3.sinaimg.cn/orj/photo.jpg')).toBe(false);
    document.body.innerHTML = VIDEO_CARD_HTML;
    const icons = document.querySelectorAll('.weibo-text img');
    for (const icon of Array.from(icons)) {
      expect(weiboImageUrl(icon, 'https://m.weibo.cn/')).toBeNull();
    }
  });

  it('mwb-video/card-video 视频卡识别为视频并保留封面，图标不入正文', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 11, 20, 12, 0, 0));
    try {
      expect(weiboDate('12-18 22:41')).toBe('2026-12-18');
      document.body.innerHTML = VIDEO_CARD_HTML;
      const post = parseWeiboPost(document, MOBILE_URL);
      expect(post?.kind).toBe('video');
      expect(post?.publishedAt).toBe('2026-12-18');
      expect(post?.text).toContain('视频文案');
      expect(post?.images).toEqual([]);
      expect(post?.videos).toHaveLength(1);
      expect(post?.videos[0]?.poster).toBe('https://wx3.sinaimg.cn/orj/poster.jpg');

      const result = await weiboSiteAdapter.extractArticle(document, window, MOBILE_URL, {});
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.article.markdown).toContain(
        '<video data-ff-id="v1" poster="https://wx3.sinaimg.cn/orj/poster.jpg"></video>',
      );
      expect(result.article.markdown).not.toContain('h5.sinaimg.cn');
      expect(result.article.markdown).not.toContain('svip_4');
      expect(result.article.cover).toBe('https://wx3.sinaimg.cn/orj/poster.jpg');
      expect(result.article.inlineImages).toEqual(['https://wx3.sinaimg.cn/orj/poster.jpg']);
    } finally {
      vi.useRealTimers();
    }
  });
});
