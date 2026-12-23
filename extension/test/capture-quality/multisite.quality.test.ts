// @vitest-environment jsdom
/**
 * 多站点剪藏质量离线检查：去隐私化最小样本 + 真实提取器（不联网）。
 * 覆盖少数派 / 掘金 / CSDN / B 站（视频与 opus）/ Unsplash / 微博 / 通用技术博客 /
 * 知乎 / 微信公众号 / YouTube 通用路径。X 与小红书由 x.quality.test.ts /
 * xiaohongshu.quality.test.ts 单独覆盖。
 */
import { describe, expect, it } from 'vitest';
import {
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  fakeXWindow,
  loadPage,
  markdownImageTargets,
} from './helpers';
import {
  BILIBILI_VIDEO_MAIN_WORLD,
  BILI_OPUS_AVATAR,
  BILI_OPUS_CONTENT_IMAGE,
  BILI_VIDEO_AVATAR,
  BILI_VIDEO_COVER,
  CSDN_AUTHOR_AVATAR,
  CSDN_CONTENT_IMAGE,
  JUEJIN_SIGNED_IMAGE,
  MULTISITE_URLS,
  SSPAI_AUTHOR_AVATAR,
  SSPAI_CONTENT_IMAGE,
  SSPAI_ORIGINAL_IMAGE,
  UNSPLASH_AVATAR,
  WECHAT_BODY_IMAGE,
  WEIBO_AVATAR,
  WEIBO_POSTER,
  ZHIHU_AVATAR,
  ZHIHU_IMAGE_UPGRADED,
  buildBilibiliOpusPage,
  buildBilibiliVideoPage,
  buildCsdnPage,
  buildGenericBlogPage,
  buildJuejinPage,
  buildSspaiPage,
  buildUnsplashPage,
  buildWechatPage,
  buildWeiboPage,
  buildYoutubePage,
  buildZhihuPage,
} from './multisite-fixtures';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';

async function extractMultisite(
  html: string,
  url: string,
  mainWorld?: Record<string, unknown> | null,
) {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), {
    expandThread: false,
    siteMainWorld: mainWorld ?? null,
  });
}

describe('多站点离线质量：少数派 / 掘金 / CSDN', () => {
  it('少数派：头像/日期/懒加载图与充电卡片、评论、延伸阅读噪音隔离', async () => {
    const article = expectArticle(await extractMultisite(buildSspaiPage(), MULTISITE_URLS.sspai));
    expect(article.title).toBe('示例文章：离线笔记分层');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.authorAvatarUrl).toBe(SSPAI_AUTHOR_AVATAR);
    expectOrder(article.markdown, [
      '第一段示例正文',
      '## 示例小节',
      SSPAI_CONTENT_IMAGE,
      '第二段示例正文',
    ]);
    expectAbsent(article.markdown, ['11 位派友已充电', '示例评论内容', '另一篇示例文章']);
    expect(article.markdown).toContain(SSPAI_CONTENT_IMAGE);
    expect(article.inlineImages).toContain(SSPAI_ORIGINAL_IMAGE);
    expect(article.imageFallbacks?.[SSPAI_ORIGINAL_IMAGE] ?? []).toContain(SSPAI_CONTENT_IMAGE);
    expect(article.inlineImages.some((url) => url.includes('supporter-avatar'))).toBe(false);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(SSPAI_CONTENT_IMAGE);
    expectAbsent(snapshot, [
      'article__charge__card',
      'supporter-avatar',
      'comments__feed',
      'related__read__wrapper',
      'app_toolbar',
    ]);
  });

  it('掘金：代码块可读，现网评论容器与文末操作条不进入正文/快照/下载清单', async () => {
    const article = expectArticle(await extractMultisite(buildJuejinPage(), MULTISITE_URLS.juejin));
    expect(article.title).toBe('示例文章：代码块与评论清洗');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-11-01');
    expect(article.authorAvatarUrl).toBeUndefined();
    expect(article.markdown).toContain('第一段示例正文');
    expect(article.markdown).toContain('```bash');
    expect(article.markdown).toContain('echo hello');
    expect(article.markdown).toContain('结尾段落');
    expectAbsent(article.markdown, ['复制', '评论正文不应进入快照', '为你推荐', '作者名片', 'action-like']);
    expect(article.inlineImages).toEqual([JUEJIN_SIGNED_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expectAbsent(snapshot, [
      '评论正文不应进入快照',
      'action-like.svg',
      'action-user~50x50',
      'bob~160x160',
      'modal-bg.png',
    ]);
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('CSDN：官方博客头像/时间/标题结构清洗与固定作者条、红包弹层过滤', async () => {
    const article = expectArticle(await extractMultisite(buildCsdnPage(), MULTISITE_URLS.csdn));
    expect(article.title).toBe('示例文章：规范与代码');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2025-11-05');
    expect(article.authorAvatarUrl).toBe(CSDN_AUTHOR_AVATAR);
    expect(article.markdown).toContain('## 第一章、概述');
    expect(article.markdown).toContain('### 二、编码参数');
    expect(article.markdown).toContain('```python');
    expect(article.markdown).toContain('import csv');
    expect(article.markdown).toContain('with open("example.csv") as f:');
    expect(article.markdown).toContain(CSDN_CONTENT_IMAGE);
    expectAbsent(article.markdown, ['****', '> ##', '推荐文章示例', '示例评论内容', 'icon-arrowwhite']);
    // 代码高亮 token（hljs-keyword 的 import / with / as）不得被误提成关键词。
    expect(article.markdown).not.toContain('## 来源信息');
    expect(article.markdown).not.toContain('**关键词：**');
    expectAbsent(article.markdown, ['关键词： import', 'import · with · as', 'const · with · as']);
    expect(article.inlineImages).toEqual([CSDN_CONTENT_IMAGE]);
    expect(markdownImageTargets(article.markdown)).toEqual([CSDN_CONTENT_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('hljs-ln-code');
    expect(snapshot).toContain('max-height:none!important');
    expectAbsent(snapshot, [
      'simple-sticky-userbar',
      'redEnvolope',
      'example-badge.png',
      'example-envelope.png',
      'example-red-avatar.png',
      'csdn-toolbar',
    ]);
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('多站点离线质量：B 站视频与 opus / Unsplash', () => {
  it('B 站视频：主世界元数据、封面与简介可靠，播放器错误浮层不进正文', async () => {
    const article = expectArticle(
      await extractMultisite(
        buildBilibiliVideoPage(),
        MULTISITE_URLS.bilibiliVideo,
        BILIBILI_VIDEO_MAIN_WORLD,
      ),
    );
    expect(article.title).toBe('示例视频标题');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.authorAvatarUrl).toBe(BILI_VIDEO_AVATAR);
    expect(article.markdown).toContain(
      `<video data-ff-id="v1" poster="${BILI_VIDEO_COVER}"></video>`,
    );
    expect(article.markdown).toContain('示例视频简介正文。');
    expectAbsent(article.markdown, [
      '首页 番剧',
      '评论噪音',
      '哔哩哔哩_bilibili',
      'example-player-error.png',
    ]);
    expect(article.videos).toHaveLength(1);
  });

  it('B 站 opus：正文只取内容容器，标题/版权条/投币弹窗隔离，作者与话题归位', async () => {
    const article = expectArticle(
      await extractMultisite(buildBilibiliOpusPage(), MULTISITE_URLS.bilibiliOpus),
    );
    expect(article.title).toBe('示例 opus 标题');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-06');
    expect(article.authorAvatarUrl).toBe(BILI_OPUS_AVATAR);
    expect(article.markdown).toContain('示例 opus 正文段落。');
    expect(article.markdown).toContain(BILI_OPUS_CONTENT_IMAGE);
    expect(article.markdown).toContain('第二段示例正文。');
    // v0.1.9：作者/日期进入轻元信息行，话题落在文末 #话题；标题/版权条/投币仍隔离。
    expect(article.markdown).toContain('作者：alice');
    expect(article.markdown.trimEnd().endsWith('#示例话题')).toBe(true);
    expectAbsent(article.markdown, ['示例 opus 标题', '本文为我原创', 'example-coin']);
    expect(article.inlineImages).toContain(BILI_OPUS_CONTENT_IMAGE);
  });

  it('Unsplash：单张主图、摄影师、头像与相关推荐隔离', async () => {
    const article = expectArticle(
      await extractMultisite(buildUnsplashPage(), MULTISITE_URLS.unsplash),
    );
    expect(article.title).toBe('示例照片标题');
    expect(article.author).toBe('Alice');
    expect(article.authorAvatarUrl).toBe(UNSPLASH_AVATAR);
    expect(article.markdown).toContain('山间清晨的示例照片');
    expect(article.markdown).toContain('摄影师：Alice');
    expectAbsent(article.markdown, ['相关推荐', 'photo-example-related']);
    expect(article.inlineImages).toHaveLength(1);
    expect(article.inlineImages[0]).toContain('photo-example-main');
    expect(article.cover).toContain('photo-example-main');
    // 单图页也要生成本地离线快照，且只保留当前主图，不带推荐区与头像。
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('<html');
    expect(snapshot).toContain('示例照片标题');
    expect(snapshot).toContain('photo-example-main');
    expectAbsent(snapshot, ['photo-example-related', '相关推荐']);
  });
});

describe('多站点离线质量：微博 / 通用技术博客', () => {
  it('微博移动端视频卡：识别视频与封面、短日期还原、图标与评论隔离', async () => {
    const article = expectArticle(await extractMultisite(buildWeiboPage(), MULTISITE_URLS.weibo));
    expect(article.title).toContain('示例视频文案');
    expect(article.author).toBe('alice');
    expect(article.published_at).toMatch(/^\d{4}-12-18$/);
    expect(article.authorAvatarUrl).toBe(WEIBO_AVATAR);
    expect(article.markdown).toContain(
      `<video data-ff-id="v1" poster="${WEIBO_POSTER}"></video>`,
    );
    expectAbsent(article.markdown, [
      'h5.sinaimg.cn',
      'example-vip.png',
      'example-video-default.png',
      '评论内容',
      'comment-noise',
      '转发 1',
    ]);
    expect(article.videos).toHaveLength(1);
    expect(article.inlineImages).toEqual([WEIBO_POSTER]);
  });

  it('通用技术博客：标题干净、段落/代码顺序稳定，页头页脚图标不进正文 Markdown', async () => {
    const article = expectArticle(
      await extractMultisite(buildGenericBlogPage(), MULTISITE_URLS.blog),
    );
    expect(article.title).toBe('示例技术文章：缓存与分页');
    expect(article.markdown).toContain('摘要段落：示例接口默认返回分页结果。');
    expect(article.markdown).toContain('const page = await loadPage({ limit: 10 });');
    expectOrder(article.markdown, [
      '## TL;DR',
      '摘要段落',
      '## 示例代码',
      'const page',
      '## 迁移建议',
      '结尾段落',
    ]);
    expectAbsent(article.markdown, ['site-logo', 'mastodon', 'Example Blog']);
  });
});

describe('多站点离线质量：知乎 / 微信公众号 / YouTube 边界', () => {
  it('知乎问题页：剥离通知前缀标题与零宽作者字符，懒加载原图升级、评论区隔离', async () => {
    const article = expectArticle(await extractMultisite(buildZhihuPage(), MULTISITE_URLS.zhihu));
    expect(article.title).toBe('示例问题标题');
    expect(article.author).toBe('alice');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.authorAvatarUrl).toBe(ZHIHU_AVATAR);
    expect(article.markdown).toContain('示例回答正文内容');
    expect(article.markdown).toContain(ZHIHU_IMAGE_UPGRADED);
    expectAbsent(article.markdown, ['封私信', '条消息', '评论噪音不应读取', '赞同 12']);
    expect(article.inlineImages).toContain(ZHIHU_IMAGE_UPGRADED);
    expect(article.snapshotHtml ?? '').not.toContain('评论噪音不应读取');
    expect(article.snapshotHtml ?? '').not.toContain('v2-comment.jpg');
  });

  it('微信公众号长文：元信息/懒加载图/摘要去 URL', async () => {
    const article = expectArticle(
      await extractMultisite(buildWechatPage(), MULTISITE_URLS.wechat),
    );
    expect(article.title).toBe('示例公众号文章标题');
    expect(article.author ?? '').toContain('alice');
    expect(article.author ?? '').toContain('示例公众号');
    expect(article.published_at).toBe('2026-12-01');
    expect(article.markdown).toContain('第一段示例正文');
    expect(article.markdown).toContain('第二段示例正文');
    expect(article.markdown).toContain(WECHAT_BODY_IMAGE);
    expect(article.excerpt ?? '').toContain('第一段示例正文');
    expect(article.excerpt ?? '').not.toContain('http');
    expect(article.excerpt ?? '').not.toContain('mmbiz.qpic.cn');
    expect(article.inlineImages).toContain(WECHAT_BODY_IMAGE);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-wechat');
  });

  it('YouTube 视频页：通用路径保留标题/作者/日期元数据且不崩溃（正文为空属已知边界）', async () => {
    const article = expectArticle(
      await extractMultisite(buildYoutubePage(), MULTISITE_URLS.youtube),
    );
    expect(article.title).toContain('示例视频标题');
    expect(article.author).toBe('Alice');
    expect(article.published_at ?? '').toContain('2026-11-20');
  });
});
