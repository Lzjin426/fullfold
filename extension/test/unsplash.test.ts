// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  parseUnsplash,
  parseUnsplashExif,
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
    expect(parsed?.authorAvatarUrl).toBe('https://images.unsplash.com/profile-1?w=64');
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

  it('真机 photos-route：JSON-LD 主图优先于 Related 瀑布流，作者按 header 取名', () => {
    document.head.innerHTML = `
      <meta property="og:title" content="Photo by Queensland, Australia on Unsplash">
      <script type="application/ld+json">${JSON.stringify({
        '@context': 'https://schema.org',
        '@type': 'ImageObject',
        creator: { '@type': 'Person', name: 'Queensland, Australia' },
        author: { '@type': 'Person', name: 'Queensland, Australia' },
        acquireLicensePage: 'https://unsplash.com/photos/surfer-on-wave-with-city-skyline-9P5xjNzkoGU',
        contentUrl:
          'https://images.unsplash.com/photo-1789758612468-85e85fc55e26?auto=format&fit=crop&q=60&ixid=NHwxMjA3fDA&ixlib=rb-4.1.0',
      })}</script>`;
    setBody(`
      <div data-testid="photos-route">
        <header>
          <a href="/@queenslandaustralia"><img alt="Go to Queensland, Australia's profile" src="https://images.unsplash.com/profile-1789494943253-10d21358fb57image?w=32"></a>
          <a href="/@queenslandaustralia">Queensland, Australia</a>
          <a href="/@queenslandaustralia">queenslandaustralia</a>
        </header>
        <div class="imageLayout">
          <img width="6203" height="4135" alt="A lone surfer on a wave with a distant city skyline at golden hour"
            src="https://images.unsplash.com/photo-1789758612468-85e85fc55e26?q=80&w=3271&auto=format">
        </div>
        <figure data-testid="asset-grid-masonry-figure" data-masonryposition="1">
          <a href="/photos/a-surfer-riding-a-wave-in-front-of-a-city-skyline-RSFKjV9y2wM">
            <img data-testid="asset-grid-masonry-img" width="8256" height="5504"
              src="https://images.unsplash.com/photo-1719886260713-f6127e297181?w=3000&auto=format">
          </a>
        </figure>
      </div>`);
    const parsed = parseUnsplash(
      document,
      'https://unsplash.com/photos/surfer-on-wave-with-city-skyline-9P5xjNzkoGU',
    );
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.url).toContain('photo-1789758612468');
    expect(parsed?.items[0]?.url).not.toContain('photo-1719886260713');
    expect(parsed?.author).toBe('Queensland, Australia');
    expect(parsed?.items[0]?.author).toBe('Queensland, Australia');
    document.head.innerHTML = '';
  });

  it('指向其它 /photos/ 的链接（即使没有 masonry 标记）也不当主图', () => {
    setBody(`
      <div data-testid="photos-route">
        <img width="6203" height="4135" src="https://images.unsplash.com/photo-main-9P5xjNzkoGU?w=2000">
        <div>
          <a href="/photos/other-RSFKjV9y2wM">
            <img width="8256" height="5504" src="https://images.unsplash.com/photo-related-big?w=3000">
          </a>
        </div>
      </div>`);
    const parsed = parseUnsplash(
      document,
      'https://unsplash.com/photos/main-9P5xjNzkoGU',
    );
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]?.url).toContain('photo-main');
  });

  it('Modal 复用底页旧 JSON-LD 时忽略其作者，改用当前弹层 header', () => {
    document.head.innerHTML = `
      <script type="application/ld+json">${JSON.stringify({
        '@type': 'ImageObject',
        author: { name: '底页旧作者' },
        acquireLicensePage: 'https://unsplash.com/photos/old-page-ABCDEFGHIJK',
        contentUrl: 'https://images.unsplash.com/photo-old-ABCDEFGHIJK?w=2000',
      })}</script>`;
    setBody(`
      <div role="dialog">
        <header><a href="/@jane">Jane Roe</a><a href="/@jane">janeroe</a></header>
        <img width="4000" height="3000" src="https://images.unsplash.com/photo-modal-9P5xjNzkoGU?w=2000">
      </div>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/modal-9P5xjNzkoGU');
    expect(parsed?.author).toBe('Jane Roe');
    expect(parsed?.items[0]?.url).toContain('photo-modal');
    expect(parsed?.items[0]?.author).toBe('Jane Roe');
    document.head.innerHTML = '';
  });

  it('没有 header/JSON-LD 时从 og:title 兜底取摄影师', () => {
    document.head.innerHTML = `<meta property="og:title" content="Photo by Sam Lee on Unsplash">`;
    setBody(`
      <div data-testid="photos-route">
        <img width="3000" height="2000" src="https://images.unsplash.com/photo-x-SamLee12345?w=1600">
      </div>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/x-SamLee12345');
    expect(parsed?.author).toBe('Sam Lee');
    document.head.innerHTML = '';
  });

  it('照片页从内联状态读取拍摄参数，并随收图载荷透传', async () => {
    // 真实 Unsplash 页面把照片 JSON 序列化进内联 script，引号是 \" 转义的。
    const rsc = `window.__DATA__={"photo":{"id":"Bkci_8qcdvQ","slug":"snow-capped-mountains","exif":{\\"make\\":\\"Canon\\",\\"model\\":\\"Canon EOS 5D Mark III\\",\\"name\\":\\"Canon, EOS 5D Mark III\\",\\"exposure_time\\":\\"1/200\\",\\"aperture\\":\\"22\\",\\"focal_length\\":\\"50.0\\",\\"iso\\":640}}};`;
    setBody(`
      <main data-testid="photos-route">
        <img width="6200" height="4100" alt="snow capped mountains"
          src="https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?q=80&w=3200">
      </main>
      <script>${rsc}</script>`);
    const url = 'https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ';
    const parsed = parseUnsplash(document, url);
    expect(parsed?.exif).toEqual({
      camera: 'Canon EOS 5D Mark III',
      lens: null,
      aperture: 'f/22',
      shutter: '1/200 s',
      iso: 640,
      focal: '50 mm',
    });
    const collected = await unsplashSiteAdapter.collectImages?.(document, window, url, {});
    expect(collected?.images[0]?.exif).toEqual(parsed?.exif);
  });

  it('内联状态缺失时仅回退相机型号详情行；图集页不带参数', () => {
    setBody(`
      <main data-testid="photos-route">
        <img width="4000" height="3000" src="https://images.unsplash.com/photo-dom-SamLee12345?w=2000">
        <div class="detailsContainer-c57bOx">
          <span class="individualDetailContainer-W80Zpw">
            <svg><desc lang="en-US">Camera</desc></svg>
            <span class="detailLabel-kTSiIH"><button>Canon, EOS 5D Mark III</button></span>
          </span>
        </div>
      </main>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/photos/x-SamLee12345');
    expect(parsed?.exif).toEqual({
      camera: 'Canon, EOS 5D Mark III',
      lens: null,
      aperture: null,
      shutter: null,
      iso: null,
      focal: null,
    });

    setBody(`
      <figure>
        <img src="https://images.unsplash.com/photo-a?w=1200">
        <a href="/photos/a">A</a>
      </figure>`);
    const gallery = parseUnsplash(document, 'https://unsplash.com/s/photos/mountain');
    expect(gallery?.kind).toBe('gallery');
    expect(gallery?.exif).toBeNull();
  });

  it('曝光时间兼容小数秒与 f/x 前缀，页面干扰值不误判', () => {
    setBody(`
      <main data-testid="photos-route">
        <img width="3000" height="2000" src="https://images.unsplash.com/photo-fmt-ABCDEFGHIJK?w=1600">
      </main>
      <script>window.__S__={"photo":{"id":"ABCDEFGHIJK","exif":{"make":null,"model":"Fujifilm X-T5","exposure_time":"0.004","aperture":"f/2.8","focal_length":"23","iso":null}}};</script>`);
    const exif = parseUnsplashExif(
      document,
      'https://unsplash.com/photos/fmt-ABCDEFGHIJK',
      document.body,
    );
    expect(exif).toEqual({
      camera: 'Fujifilm X-T5',
      lens: null,
      aperture: 'f/2.8',
      shutter: '1/250 s',
      iso: null,
      focal: '23 mm',
    });
  });
});
