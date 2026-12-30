// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  parseUnsplash,
  parseUnsplashExif,
  parseUnsplashPublishedAt,
  unsplashPageKind,
  unsplashSiteAdapter,
} from '../src/lib/sites/unsplash';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import { unsplashFallbackUrls, upgradeImageUrl } from '../src/lib/imageFetch';
import { unsplashPhotoToken } from '../src/lib/sites/unsplashUrl';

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

  it('Unsplash+ premium_photo / premium_vector 各签名/尺寸变体 token 一致', () => {
    expect(
      unsplashPhotoToken(
        'https://plus.unsplash.com/premium_vector-1720000000000-abcdef?w=800&fit=max&s=xyz&ixid=1',
      ),
    ).toBe('premium_vector-1720000000000-abcdef');
    expect(
      unsplashPhotoToken(
        'https://images.unsplash.com/premium_photo-1661962296434-9d5f0f2f0d1a?w=200&h=200&crop=faces&signed=abc',
      ),
    ).toBe('premium_photo-1661962296434-9d5f0f2f0d1a');
    expect(
      unsplashPhotoToken(
        'https://images.unsplash.com/premium_vector-1720000000000-abcdef?auto=format&fit=max&w=1200',
      ),
    ).toBe('premium_vector-1720000000000-abcdef');
    expect(
      unsplashPhotoToken(
        'https://images.unsplash.com/premium_photo-1661962296434-9d5f0f2f0d1a?auto=format&w=2400&q=90',
      ),
    ).toBe('premium_photo-1661962296434-9d5f0f2f0d1a');
  });

  it('作品详情摘要进入 SiteCollectedImages.collectImages 和正文 excerpt', async () => {
    document.head.innerHTML = '';
    setBody(`
      <main data-testid="photos-route">
        <img width="6000" height="4000" alt="Canal at night"
          src="https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?w=1200">
        <figcaption>Evening canal along the old town</figcaption>
      </main>`);
    const url = 'https://unsplash.com/photos/canal-night-MR5PWA0d8Ic';
    const collected = await unsplashSiteAdapter.collectImages?.(document, window, url, {});
    expect(collected?.excerpt).toBe('Evening canal along the old town');
    expect(collected?.sourceUrl).toBe(url);
    const article = await unsplashSiteAdapter.extractArticle(document, window, url, {});
    expect(article.ok).toBe(true);
    if (!article.ok) return;
    expect(article.article.excerpt).toBe('Evening canal along the old town');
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

describe('Unsplash 单图页标题/日期/EXIF/快照回归', () => {
  const PAGE_URL = 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw';
  const MAIN_PHOTO =
    'https://images.unsplash.com/photo-1496966996439-9ac6f5ef56e2?ixid=NHwxMjA3fDA%3D&ixlib=rb-4.1.0&q=95';
  const REAL_PAGE = `
    <div data-testid="photos-route">
      <header>
        <a href="/@aleksdahlberg"><img alt="Go to Aleks Dahlberg's profile" src="https://images.unsplash.com/profile-123?w=64"></a>
        <a href="/@aleksdahlberg">Aleks Dahlberg</a>
      </header>
      <main>
        <h1>Jagged dark mountain peaks with snow</h1>
        <figure>
          <img alt="landscape photography of mountains" width="3872" height="2592"
            srcset="https://images.unsplash.com/photo-1496966996439-9ac6f5ef56e2?ixid=NHwxMjA3fDA%3D&ixlib=rb-4.1.0&w=800 800w,
                    https://images.unsplash.com/photo-1496966996439-9ac6f5ef56e2?ixid=NHwxMjA3fDA%3D&ixlib=rb-4.1.0&w=3872 3872w">
        </figure>
        <div class="photo-info">
          <p>Morning light on the monoliths.</p>
          <div class="date-row"><span>Published on June 9, 2017</span></div>
          <div class="detailRow">
            <svg><desc>Camera</desc></svg><span>NIKON CORPORATION, NIKON 1 V1</span>
          </div>
        </div>
        <figure data-testid="asset-grid-masonry-figure" data-masonryposition="1">
          <a href="/photos/other-photo-RSFKjV9y2wM">
            <img src="https://images.unsplash.com/photo-1111111111111-aaaaaaaaaaaa?w=3000">
          </a>
        </figure>
      </main>
    </div>`;

  it('标题取页面主标题而非小写 alt，解析可见发布日期与相机型号', async () => {
    document.head.innerHTML =
      '<title>Jagged dark mountain peaks with snow - Free Photo on Unsplash</title>';
    setBody(REAL_PAGE);
    try {
      const parsed = parseUnsplash(document, PAGE_URL);
      expect(parsed?.title).toBe('Jagged dark mountain peaks with snow');
      expect(parsed?.title).not.toBe('landscape photography of mountains');
      expect(parsed?.publishedAt).toBe('2017-06-09');
      expect(parseUnsplashPublishedAt(document, PAGE_URL)).toBe('2017-06-09');
      expect(parsed?.exif?.camera).toBe('NIKON CORPORATION, NIKON 1 V1');
      expect(parsed?.items).toHaveLength(1);
      expect(parsed?.items[0]?.url).toBe(MAIN_PHOTO);
      expect(parsed?.author).toBe('Aleks Dahlberg');

      const result = await unsplashSiteAdapter.extractArticle(document, window, PAGE_URL, {});
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.article.title).toBe('Jagged dark mountain peaks with snow');
      expect(result.article.author).toBe('Aleks Dahlberg');
      expect(result.article.published_at).toBe('2017-06-09');
      expect(result.article.cover).toBe(MAIN_PHOTO);
      expect(result.article.imageMeta?.[MAIN_PHOTO]?.exif?.camera).toBe(
        'NIKON CORPORATION, NIKON 1 V1',
      );

      // 单图页也要有离线快照，只保留当前主图，不带推荐瀑布流或头像。
      const html = result.article.snapshotHtml ?? '';
      expect(html).toContain('<html');
      expect(html).toContain('Jagged dark mountain peaks with snow');
      expect(html).toContain('Published on June 9, 2017');
      expect(html).toContain('photo-1496966996439-9ac6f5ef56e2');
      expect(html).not.toContain('photo-1111111111111');
      expect(html).not.toContain('profile-123');
      expect(result.article.inlineImages).toEqual([MAIN_PHOTO]);
    } finally {
      document.head.innerHTML = '';
      setBody('');
    }
  });

  it('页内一键 Unsplash 详情同样落盘日期、EXIF 与快照', async () => {
    document.head.innerHTML =
      '<title>Jagged dark mountain peaks with snow - Free Photo on Unsplash</title>';
    setBody(REAL_PAGE);
    try {
      const result = await runInlineExtraction(document, window, {
        site: 'unsplash',
        kind: 'unsplash-photo',
        selector: '[data-testid="photos-route"]',
        pageUrl: PAGE_URL,
        pageTitle: document.title,
      });
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.article.title).toBe('Jagged dark mountain peaks with snow');
      expect(result.article.author).toBe('Aleks Dahlberg');
      expect(result.article.published_at).toBe('2017-06-09');
      expect(result.article.imageMeta?.[MAIN_PHOTO]?.exif).toEqual({
        camera: 'NIKON CORPORATION, NIKON 1 V1',
        lens: null,
        aperture: null,
        shutter: null,
        iso: null,
        focal: null,
      });
      expect(result.article.snapshotHtml ?? '').toContain('Jagged dark mountain peaks with snow');
      expect(result.article.inlineImages).toEqual([MAIN_PHOTO]);
    } finally {
      document.head.innerHTML = '';
      setBody('');
    }
  });

  it('只有 Camera 标签没有值时不把「Camera」误当相机名', () => {
    document.head.innerHTML = '';
    setBody(`
      <main data-testid="photos-route">
        <img width="4000" height="3000" src="https://images.unsplash.com/photo-nocam-ABCDEFGHIJK?w=2000">
        <div class="detailRow"><svg><desc>Camera</desc></svg></div>
      </main>`);
    try {
      const parsed = parseUnsplash(document, 'https://unsplash.com/photos/nocam-ABCDEFGHIJK');
      expect(parsed?.exif).toBeNull();
    } finally {
      setBody('');
    }
  });
});


describe('Unsplash 首页与卡片元数据', () => {
  it('首页与本地化首页归 gallery，详情仍是 photo', () => {
    expect(unsplashPageKind('https://unsplash.com/')).toBe('gallery');
    expect(unsplashPageKind('https://unsplash.com/zh')).toBe('gallery');
    expect(unsplashPageKind('https://unsplash.com/zh/')).toBe('gallery');
    expect(unsplashPageKind('https://unsplash.com/pt-BR/')).toBe('gallery');
    expect(unsplashPageKind('https://unsplash.com/photos/abc-9P5xjNzkoGU')).toBe('photo');
    expect(unsplashPageKind('https://unsplash.com/zh/photos/abc-9P5xjNzkoGU')).toBe('photo');
  });

  it('首页卡片：下载链接在作品锚点之前也只取作品原页，过滤头像/广告', async () => {
    setBody(`
      <header><a href="/photos/nav-AAAA"><img src="https://images.unsplash.com/photo-nav?w=400"></a></header>
      <figure id="card-a" data-testid="asset-grid-masonry-figure">
        <a class="downloadButtonContainer showOnHover" href="/photos/canal-night-MR5PWA0d8Ic/download">下载</a>
        <a href="/photos/canal-night-MR5PWA0d8Ic">
          <img src="https://images.unsplash.com/photo-123?ixid=abc&w=400&h=300&crop=faces&q=60"
            srcset="https://images.unsplash.com/photo-123?ixid=abc&w=800 800w, https://images.unsplash.com/photo-123?ixid=abc&w=2400 2400w"
            alt="Canal at night">
        </a>
        <a href="/@alice">Alice</a>
      </figure>
      <figure id="ad" data-testid="asset-grid-masonry-figure">
        <a href="https://www.istockphoto.com/x"><img src="https://images.unsplash.com/photo-ad?w=1200"></a>
      </figure>`);
    const parsed = parseUnsplash(document, 'https://unsplash.com/');
    expect(parsed?.kind).toBe('gallery');
    expect(parsed?.items).toHaveLength(1);
    expect(parsed?.items[0]).toMatchObject({
      author: 'Alice',
      sourceUrl: 'https://unsplash.com/photos/canal-night-MR5PWA0d8Ic',
      alt: 'Canal at night',
    });
    expect(parsed?.items[0]?.url).toContain('ixid=abc');
    expect(parsed?.items[0]?.url).not.toContain('crop=');
    expect(parsed?.items[0]?.url).not.toContain('w=');
    const collected = await unsplashSiteAdapter.collectImages?.(
      document,
      window,
      'https://unsplash.com/',
      {},
    );
    expect(collected?.sourceUrl).toBe('https://unsplash.com/');
    expect(collected?.images[0]).toMatchObject({
      alt: 'Canal at night',
      author: 'Alice',
      sourceUrl: 'https://unsplash.com/photos/canal-night-MR5PWA0d8Ic',
    });
  });

  it('首页悬停卡片经 runInlineExtraction 只收当前卡片原图与原页', async () => {
    const doc = new DOMParser().parseFromString(
      `<!doctype html><html><body>
        <figure id="card-a" data-testid="asset-grid-masonry-figure">
          <a href="/photos/canal-night-MR5PWA0d8Ic/download">下载</a>
          <img src="https://images.unsplash.com/photo-123?w=400&crop=faces" alt="Canal at night">
          <a href="/photos/canal-night-MR5PWA0d8Ic">原页</a>
          <a href="/@alice">Alice</a>
        </figure>
        <figure id="card-b" data-testid="asset-grid-masonry-figure">
          <img src="https://images.unsplash.com/photo-other?w=400" alt="Other">
          <a href="/photos/other-ABCDEFGHIJK">原页</a>
        </figure>
      </body></html>`,
      'text/html',
    );
    doc.querySelector('#card-a')!.setAttribute('data-fullfold-inline-target', 'tok');
    const result = await runInlineExtraction(doc, window, {
      site: 'unsplash',
      kind: 'unsplash-card',
      selector: '[data-fullfold-inline-target="tok"]',
      pageUrl: 'https://unsplash.com/',
      pageTitle: 'Unsplash',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.inlineImages).toHaveLength(1);
    expect(result.article.inlineImages[0]).toContain('photo-123');
    expect(result.article.inlineImages[0]).not.toContain('crop=');
    expect(result.article.sourceUrl).toBe('https://unsplash.com/photos/canal-night-MR5PWA0d8Ic');
    expect(result.article.author).toBe('Alice');
  });

  it('列表卡片从内联状态取自身 published_at 并随收图负载下传', async () => {
    document.documentElement.innerHTML = `<head><script>
      window.__DATA__ = {"photos":[
        {"id":"9P5xjNzkoGU","slug":"canal-night-MR5PWA0d8Ic","created_at":"2021-07-08T10:00:00Z"}
      ]};
    </script></head><body>
      <figure>
        <img src="https://images.unsplash.com/photo-123?w=400&crop=faces" alt="Canal at night">
        <a href="/photos/canal-night-MR5PWA0d8Ic">原页</a>
        <a href="/@alice">Alice</a>
      </figure>
    </body>`;
    const parsed = parseUnsplash(document, 'https://unsplash.com/');
    expect(parsed?.items[0]?.publishedAt).toBe('2021-07-08');
    const collected = await unsplashSiteAdapter.collectImages?.(
      document,
      window,
      'https://unsplash.com/',
      {},
    );
    expect(collected?.images[0]?.publishedAt).toBe('2021-07-08');
  });
});
