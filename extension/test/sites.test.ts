// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  hostMatches,
  refererForImage,
  unsplashFallbackUrls,
  upgradeImageUrl,
  wechatFallbackUrls,
} from '../src/lib/imageFetch';
import { shouldShowSitePanel, shouldShowSiteToggle } from '../src/lib/selection';

describe('站点注册表与图床工具', () => {
  it('站点按 URL 唯一路由，普通网页零命中回退 Defuddle', () => {
    expect(findAdapter('https://x.com/a/status/1')?.id).toBe('x');
    expect(findAdapter('https://unsplash.com/photos/a')?.id).toBe('unsplash');
    expect(findAdapter('https://www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b')?.id).toBe('xiaohongshu');
    expect(findAdapter('https://www.bilibili.com/read/cv123')?.id).toBe('bilibili');
    // 视频 / 番剧页不再被 B 站适配器接管，回退 Defuddle 通用路径
    expect(findAdapter('https://www.bilibili.com/video/BV1xx411c7mD')?.id).toBe('bilibili');
    expect(findAdapter('https://www.bilibili.com/bangumi/play/ep123456')).toBeNull();
    expect(findAdapter('https://example.com/post')).toBeNull();
    // 新批次：知乎 / 微博 / Pinterest 只接管内容页
    expect(findAdapter('https://www.zhihu.com/question/123/answer/456')?.id).toBe('zhihu');
    expect(findAdapter('https://zhuanlan.zhihu.com/p/654321')?.id).toBe('zhihu');
    expect(findAdapter('https://www.zhihu.com/people/a')).toBeNull();
    expect(findAdapter('https://m.weibo.cn/detail/5012345678901234')?.id).toBe('weibo');
    expect(findAdapter('https://weibo.com/u/1234567890')).toBeNull();
    expect(findAdapter('https://www.pinterest.com/pin/123456789012345678/')?.id).toBe('pinterest');
    expect(findAdapter('https://www.pinterest.com/alice/')?.id).toBe('pinterest');
    // X 子域排除规则保持原样
    expect(findAdapter('https://developer.x.com/docs')).toBeNull();
    // 首批 9 个公开站点适配器只接管内容页，非内容页回退通用路径
    expect(findAdapter('https://data.nlr.gov/submissions/45')?.id).toBe('nlr');
    expect(findAdapter('https://data.nlr.gov/')).toBeNull();
    expect(findAdapter('https://arxiv.org/abs/2601.00001')?.id).toBe('arxiv');
    expect(findAdapter('https://arxiv.org/html/2601.00001')?.id).toBe('arxiv');
    expect(findAdapter('https://arxiv.org/list/cs.CL/recent')).toBeNull();
    expect(findAdapter('https://www.nature.com/articles/s41586-021-03819-2')?.id).toBe('nature');
    expect(findAdapter('https://www.nature.com/nature')).toBeNull();
    expect(findAdapter('https://en.wikipedia.org/wiki/Web_scraping')?.id).toBe('wikipedia');
    expect(findAdapter('https://en.wikipedia.org/wiki/Special:RecentChanges')).toBeNull();
    // 畸形 percent 编码不能抛 URIError 拖垮路由：回退通用路径。
    expect(() => findAdapter('https://en.wikipedia.org/wiki/%E0%A4%A')).not.toThrow();
    expect(findAdapter('https://en.wikipedia.org/wiki/%E0%A4%A')).toBeNull();
    expect(() => findAdapter('not-a-valid-url')).not.toThrow();
    expect(findAdapter('not-a-valid-url')).toBeNull();
    // GitHub 复用 main githubUrl 单一真相源：仓库 / Issue / PR 接管，保留路由不误认。
    expect(findAdapter('https://github.com/alice/repo')?.id).toBe('github');
    expect(findAdapter('https://github.com/alice/example-repo/issues/42')?.id).toBe('github');
    expect(findAdapter('https://github.com/alice/example-repo/pull/43')?.id).toBe('github');
    expect(findAdapter('https://github.com/alice/example-repo/issues')).toBeNull();
    expect(findAdapter('https://github.com/blog/foo')).toBeNull();
    expect(findAdapter('https://github.com/dashboard/x')).toBeNull();
    expect(findAdapter('https://github.com/gist/alice')).toBeNull();
    expect(findAdapter('https://github.com/settings/profile')).toBeNull();
    expect(findAdapter('https://developer.mozilla.org/en-US/docs/Web/API/Fetch_API')?.id).toBe(
      'mdn',
    );
    expect(findAdapter('https://developer.mozilla.org/en-US/')).toBeNull();
    expect(findAdapter('https://alice.substack.com/p/example-post')?.id).toBe('substack');
    expect(findAdapter('https://substack.com/home')).toBeNull();
    expect(findAdapter('https://medium.com/@alice/example-story-1234567890ab')?.id).toBe('medium');
    expect(findAdapter('https://medium.com/about')).toBeNull();
    expect(findAdapter('https://21st.dev/community/components/alice/glow-card')?.id).toBe(
      'twentyfirst',
    );
    expect(
      findAdapter('https://21st.dev/community/components/alice/glow-card/variant')?.id,
    ).toBe('twentyfirst');
    expect(findAdapter('https://21st.dev/')).toBeNull();
  });

  it('refererForImage 覆盖 B 站、小红书与 Unsplash', () => {
    expect(refererForImage('https://i0.hdslb.com/a.jpg', 'https://b23.tv/x')).toBe(
      'https://www.bilibili.com/',
    );
    expect(refererForImage('https://sns-img-qc.xhscdn.com/a.jpg', 'https://example.com')).toBe(
      'https://www.xiaohongshu.com/',
    );
    expect(refererForImage('https://images.unsplash.com/photo-1', 'https://example.com')).toBe(
      'https://unsplash.com/',
    );
    // 微博 / Pinterest / 掘金 / CSDN / 少数派图床各用主站 Referer（含防伪域边界）
    expect(refererForImage('https://wx1.sinaimg.cn/orj/abc.jpg', 'https://example.com')).toBe(
      'https://weibo.com/',
    );
    expect(refererForImage('https://i.pinimg.com/originals/a.jpg', 'https://example.com')).toBe(
      'https://www.pinterest.com/',
    );
    expect(refererForImage('https://p3-juejin.byteimg.com/tos-cn-i/a.jpg', 'https://example.com')).toBe(
      'https://juejin.cn/',
    );
    expect(refererForImage('https://img-blog.csdnimg.cn/a.png', 'https://example.com')).toBe(
      'https://blog.csdn.net/',
    );
    expect(refererForImage('https://cdn.sspai.com/a.jpg', 'https://example.com')).toBe(
      'https://sspai.com/',
    );
    expect(refererForImage('https://evil-sinaimg.cn/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    expect(refererForImage('https://evil-pinimg.com/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    // 微信图床与头像域都固定用公众号 Referer（含防伪域边界）
    expect(refererForImage('https://mmbiz.qpic.cn/a.jpg', 'https://example.com')).toBe(
      'https://mp.weixin.qq.com/',
    );
    expect(refererForImage('https://wx.qlogo.cn/mmhead/abc/0', 'https://example.com')).toBe(
      'https://mp.weixin.qq.com/',
    );
    expect(refererForImage('https://evil-qpic.cn/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    // 冒名子域不能借到公众号 Referer
    expect(refererForImage('https://evil-mmbiz.qpic.cn/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    expect(refererForImage('https://evil-qlogo.cn/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    expect(refererForImage('https://example.com/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    // 域名后缀必须有点边界，仿冒域不能拿到主站 Referer。
    expect(refererForImage('https://evil-hdslb.com/a.jpg', 'https://example.com/post')).toBe(
      'https://example.com/post',
    );
    expect(hostMatches('evil-hdslb.com', 'hdslb.com')).toBe(false);
    expect(hostMatches('i0.hdslb.com', 'hdslb.com')).toBe(true);
  });

  it('upgradeImageUrl 去 B 站后缀、清洗 Unsplash 裁切并保护签名链接', () => {
    expect(upgradeImageUrl('//i0.hdslb.com/bfs/a.jpg@100w_100h.webp')).toBe(
      'https://i0.hdslb.com/bfs/a.jpg',
    );
    const clean = upgradeImageUrl('https://images.unsplash.com/photo-1?ixid=x&w=800&crop=faces&q=50');
    expect(clean).toContain('ixid=x');
    expect(clean).toContain('q=95');
    expect(clean).not.toContain('w=');
    expect(clean).not.toContain('crop=');
    const signed = 'https://images.unsplash.com/photo-1?ixid=x&s=secret&w=800';
    expect(upgradeImageUrl(signed)).toBe(signed);
    expect(upgradeImageUrl('https://plus.unsplash.com/premium?w=800&s=secret')).toContain(
      'w=800',
    );
    expect(unsplashFallbackUrls(signed)).toEqual([]);
    expect(unsplashFallbackUrls(clean)[0]).toContain('w=3840');
  });

  it('微信图床升级失败可回退带 webp 的原始压缩地址', () => {
    expect(
      wechatFallbackUrls('https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&wxfrom=5'),
    ).toEqual(['https://mmbiz.qpic.cn/mmbiz_jpg/abc/640?wx_fmt=jpeg&wxfrom=5&tp=webp']);
    // 没有 wx_fmt 的签名链接不擅自加参数
    expect(wechatFallbackUrls('https://mmbiz.qpic.cn/a/640?wxfrom=5')).toEqual([]);
    expect(wechatFallbackUrls('https://mmbiz.qpic.cn/a/640?wx_fmt=jpeg&tp=webp')).toEqual([]);
    expect(wechatFallbackUrls('https://cdn.example.com/a.jpg')).toEqual([]);
    // 冒名域不享受升级/回退
    expect(wechatFallbackUrls('https://evil-mmbiz.qpic.cn/a/640?wx_fmt=jpeg')).toEqual([]);
    expect(
      upgradeImageUrl('https://evil-mmbiz.qpic.cn/a/640?wx_fmt=jpeg&tp=webp'),
    ).toBe('https://evil-mmbiz.qpic.cn/a/640?wx_fmt=jpeg&tp=webp');
  });

  it('识别到站点即显示识别条，图片页签不显示文章专用开关', () => {
    expect(shouldShowSitePanel({ hasSite: true })).toBe(true);
    expect(shouldShowSitePanel({ hasSite: false })).toBe(false);
    expect(shouldShowSiteToggle({ hasToggle: true, tabView: 'article' })).toBe(true);
    expect(shouldShowSiteToggle({ hasToggle: true, tabView: 'images' })).toBe(false);
  });
});
