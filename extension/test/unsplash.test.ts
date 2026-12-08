// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  parseUnsplash,
  unsplashPageKind,
  unsplashSiteAdapter,
} from '../src/lib/sites/unsplash';
import { unsplashFallbackUrls, upgradeImageUrl } from '../src/lib/imageFetch';

function setBody(html: string): void {
  document.body.innerHTML = html;
}

const PHOTO = 'https://images.unsplash.com/photo-123?ixid=abc&w=400&h=300&crop=faces&q=60';

describe('Unsplash 适配', () => {
  it('照片详情页只取唯一主图，屏蔽 Related 与头像', () => {
    setBody(`
      <main>
        <a href="/@jane"><img src="https://images.unsplash.com/profile-1?w=64"></a>
        <figure>
          <img alt="主作品" src="${PHOTO}"
            srcset="https://images.unsplash.com/photo-123?ixid=abc&w=800 800w, https://images.unsplash.com/photo-123?ixid=abc&w=2400 2400w">
          <figcaption>山间清晨</figcaption>
        </figure>
        <section data-testid="related-photos">
          <figure><img src="https://images.unsplash.com/photo-related?w=800"><a href="/photos/rel">related</a></figure>
        </section>
      </main>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/abc');
    expect(parsed?.kind).toBe('photo');
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.url).toContain('photo-123');
    expect(parsed?.items[0]?.url).not.toContain('w=400');
    expect(parsed?.items[0]?.url).toContain('ixid=abc');
  });

  it('Modal 弹层优先，不混入背景瀑布流', () => {
    setBody(`
      <main><figure><img src="https://images.unsplash.com/photo-bg?w=800"><a href="/photos/bg">bg</a></figure></main>
      <div role="dialog">
        <figure>
          <img alt="弹层作品" src="https://images.unsplash.com/photo-modal?w=1600">
          <a href="/@john">John Doe</a><a href="/photos/modal">原页</a>
        </figure>
      </div>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/modal');
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.url).toContain('photo-modal');
    expect(parsed?.items[0]?.url).toContain('q=95');
    expect(parsed?.items[0]?.author).toBe('John Doe');
  });

  it('照片页无宽高属性时保留首张主图，Modal 旧 og:url 不污染原页', () => {
    document.head.innerHTML = `
      <meta property="og:url" content="https://unsplash.com/s/photos/mountain">
      <meta property="og:title" content="Misty lake with mountain">`;
    setBody(`
      <div role="dialog">
        <img src="https://images.unsplash.com/photo-main?w=1600">
        <img src="https://images.unsplash.com/photo-second?w=1600">
        <figure data-testid="sponsored">
          <img src="https://images.unsplash.com/photo-ad?w=1600">
        </figure>
        <a href="/@jane">Jane</a>
      </div>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/modal?utm_source=x#photo');
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.url).toContain('photo-main');
    expect(parsed?.items[0]?.sourceUrl).toBe('https://unsplash.com/photos/modal');
    expect(parsed?.title).toBe('Misty lake with mountain');
    document.head.innerHTML = '';
  });

  it('合集页过滤广告与头像，逐张记录摄影师和原页', () => {
    setBody(`
      <main><h1>Mountain</h1></main>
      <div class="masonry">
        <figure>
          <img src="https://images.unsplash.com/profile-alice?w=32" alt="Go to Alice's profile">
          <img src="https://images.unsplash.com/photo-a?w=1200">
          <a href="/@alice"><img alt="Go to Alice's profile" src="https://images.unsplash.com/profile-alice?w=32"></a>
          <a href="/photos/a">A</a>
        </figure>
        <figure>
          <img src="https://images.unsplash.com/photo-b?w=1200">
          <a href="/@bob">Bob</a><a href="/photos/b">B</a>
        </figure>
        <figure>
          <a href="https://www.istockphoto.com/x"><img src="https://images.unsplash.com/photo-ad?w=1200"></a>
        </figure>
        <figure>
          <img src="https://images.unsplash.com/profile-9?w=64"><a href="/@carol">Carol</a>
        </figure>
      </div>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/s/photos/mountain');
    expect(parsed?.items).toHaveLength(2);
    expect(parsed?.items[0]?.url).toContain('photo-a');
    expect(parsed?.items[1]?.url).toContain('photo-b');
    expect(parsed?.items[0]?.author).toBe('Alice');
    expect(parsed?.items[0]?.sourceUrl).toBe('https://unsplash.com/photos/a');
    expect(unsplashSiteAdapter.probe(document, 'https://unsplash.com/s/photos/mountain')?.preferredTab).toBe('images');
  });

  it('签名/plus 链接绝不改参数，普通图保留 ixid 去裁切并支持 4K 降级', () => {
    const signed = 'https://plus.unsplash.com/premium_photo-1?ixid=x&s=secret&w=800&crop=faces';
    expect(upgradeImageUrl(signed)).toBe(signed);
    const upgraded = upgradeImageUrl(PHOTO);
    expect(upgraded).toContain('ixid=abc');
    expect(upgraded).not.toContain('crop=');
    expect(upgraded).not.toContain('w=');
    const fallback = unsplashFallbackUrls(upgraded);
    expect(fallback[0]).toContain('w=3840');
    expect(fallback[0]).toContain('q=90');
    expect(unsplashFallbackUrls(signed)).toEqual([]);
    expect(unsplashPageKind('https://unsplash.com/collections/1/x')).toBe('collection');
    expect(unsplashPageKind('https://unsplash.com/zh/photos/abc')).toBe('photo');
    expect(unsplashPageKind('https://unsplash.com/zh/s/photos/mountain')).toBe('gallery');
  });

  it('保存为作品卡时 html 为空并带摄影师与原页', async () => {
    setBody(`
      <main><figure>
        <img alt="晨雾" src="https://images.unsplash.com/photo-1?w=2000">
        <a href="/@jane">Jane</a><a href="/photos/1">原页</a>
      </figure></main>`);
    const result = await unsplashSiteAdapter.extractArticle(
      document,
      window,
      'https://unsplash.com/photos/1',
      {},
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.html).toBe('');
    expect(result.article.author).toBe('Jane');
    expect(result.article.markdown).toContain('摄影师：Jane');
    expect(result.article.markdown).toContain('https://unsplash.com/photos/1');
  });
});
