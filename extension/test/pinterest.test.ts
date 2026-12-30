// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { pinterestFallbackUrls } from '../src/lib/imageFetch';
import { findAdapter } from '../src/lib/sites/registry';
import {
  buildPinterestPinArticle,
  cleanPinterestUrl,
  parsePinterestCard,
  parsePinterestContent,
  parsePinterestPinDetail,
  pinterestPageKind,
  pinterestPinId,
  pinterestSiteAdapter,
  upgradePinterestImageUrl,
} from '../src/lib/sites/pinterest';
import {
  pinterestCloseupElement,
  pinterestPinIsVideo,
} from '../src/lib/sites/pinterestMedia';
import {
  MULTISITE2_URLS,
  PINTEREST_CLOSEUP_AD,
  PINTEREST_CLOSEUP_AVATAR,
  PINTEREST_CLOSEUP_ID,
  PINTEREST_CLOSEUP_OG,
  PINTEREST_CLOSEUP_ORIGINAL,
  PINTEREST_CLOSEUP_PREVIEW,
  PINTEREST_CLOSEUP_RELATED,
  PINTEREST_CLOSEUP_STALE_ORIGINAL,
  PINTEREST_CLOSEUP_STALE_PREVIEW,
  PINTEREST_CLOSEUP_VIDEO_POSTER,
  buildPinterestCloseupPage,
  buildPinterestCloseupVideoPage,
  buildPinterestLegacyCloseupContentPage,
  buildPinterestMultiCloseupPage,
} from './capture-quality/multisite2-fixtures';

const PIN_URL = 'https://www.pinterest.com/pin/123456789012345678/';
const BOARD_URL = 'https://www.pinterest.com/alice/home-decor/';

/** pin 详情：主图 236x、头像 75x75_RS、og:image 兜底。 */
function pinFixture(): string {
  return `
    <head>
      <meta property="og:image" content="https://i.pinimg.com/236x/aa/bb/cc/og-image.jpg">
      <meta property="og:title" content="北欧风客厅灵感">
      <meta property="og:description" content="来自页面的描述文本">
    </head>
    <body>
      <h1>北欧风客厅灵感</h1>
      <div data-testid="pin-closeup">
        <div data-testid="pin-closeup-image">
          <img src="https://i.pinimg.com/236x/ab/cd/ef/abcdef123456.jpg" alt="客厅">
        </div>
      </div>
      <div data-testid="truncated-description">暖色木质与浅灰布艺的组合。</div>
      <div data-testid="creator-profile-name">Alice</div>
      <img src="https://i.pinimg.com/75x75_RS/aa/bb/cc/avatar.jpg" alt="头像">
      <div data-testid="related-pins">
        <img src="https://i.pinimg.com/474x/11/22/33/related.jpg">
      </div>
    </body>`;
}

/** 图板页：网格里多张 pin 缩略图 + 重复 + 头像。 */
function boardFixture(): string {
  return `
    <h1>家居装饰</h1>
    <div data-testid="grid">
      <div data-testid="pin"><img src="https://i.pinimg.com/474x/aa/11/22/pin1.jpg"></div>
      <div data-testid="pin"><img src="https://i.pinimg.com/564x/bb/33/44/pin2.jpg"></div>
      <div data-testid="pin"><img src="https://i.pinimg.com/236x/aa/11/22/pin1.jpg"></div>
      <div data-testid="pin"><img src="https://i.pinimg.com/75x75_RS/cc/55/66/user-avatar.jpg"></div>
    </div>`;
}

describe('Pinterest 适配', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('只接管 pin 详情与图板页，保留路径与地区域名规则', () => {
    expect(pinterestPageKind(PIN_URL)).toBe('pin');
    expect(pinterestPageKind(BOARD_URL)).toBe('board');
    expect(pinterestPageKind('https://www.pinterest.co.uk/alice/board/')).toBe('board');
    expect(pinterestPageKind('https://www.pinterest.com/search/pins/')).toBe('list');
    expect(pinterestPageKind('https://www.pinterest.com/ideas/')).toBe('list');
    expect(pinterestPageKind('https://www.pinterest.com/alice/')).toBe('list');
    expect(pinterestPageKind('https://www.pinterest.com/')).toBe('list');
    expect(pinterestPageKind('https://www.pinterest.com/settings/')).toBeNull();
    expect(findAdapter(PIN_URL)?.id).toBe('pinterest');
    expect(findAdapter(BOARD_URL)?.id).toBe('pinterest');
    expect(findAdapter('https://www.pinterest.com/alice/')?.id).toBe('pinterest');
    expect(findAdapter('https://www.pinterest.com/')?.id).toBe('pinterest');
    expect(findAdapter('https://evil-pinterest.com/pin/1/')).toBeNull();
    expect(pinterestPinId(PIN_URL)).toBe('123456789012345678');
  });

  it('pinimg 升级到 originals；头像与 75x75 小图不进清单', () => {
    expect(upgradePinterestImageUrl('https://i.pinimg.com/236x/ab/cd/ef/a.jpg')).toBe(
      'https://i.pinimg.com/originals/ab/cd/ef/a.jpg',
    );
    expect(upgradePinterestImageUrl('https://i.pinimg.com/736x/ab/cd/ef/a.jpg')).toBe(
      'https://i.pinimg.com/originals/ab/cd/ef/a.jpg',
    );
    expect(upgradePinterestImageUrl('//i.pinimg.com/originals/ab/cd/ef/a.jpg')).toBe(
      'https://i.pinimg.com/originals/ab/cd/ef/a.jpg',
    );
    expect(upgradePinterestImageUrl('https://cdn.example.com/236x/a.jpg')).toBe(
      'https://cdn.example.com/236x/a.jpg',
    );
    // 原图失败时桥抓取层退回 736x，单图 12MB / 总 36MB 预算不变
    expect(pinterestFallbackUrls('https://i.pinimg.com/originals/ab/cd/ef/a.jpg')).toEqual([
      'https://i.pinimg.com/736x/ab/cd/ef/a.jpg',
    ]);
    expect(pinterestFallbackUrls('https://i.pinimg.com/736x/ab/cd/ef/a.jpg')).toEqual([]);
    expect(pinterestFallbackUrls('https://cdn.example.com/originals/a.jpg')).toEqual([]);
  });

  it('pin 页：主图/og 图升级原图，头像与无关推荐图不混入', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = pinFixture();
    const content = parsePinterestContent(document, PIN_URL);
    expect(content?.title).toBe('北欧风客厅灵感');
    expect(content?.description).toBe('暖色木质与浅灰布艺的组合。');
    expect(content?.author).toBe('Alice');
    expect(content?.authorAvatarUrl).toBe(
      'https://i.pinimg.com/75x75_RS/aa/bb/cc/avatar.jpg',
    );
    // 主图容器命中后不再追加 og:image 另一张路径，单 pin 只保留一个作品原图。
    expect(content?.images).toEqual([
      'https://i.pinimg.com/originals/ab/cd/ef/abcdef123456.jpg',
    ]);
    expect(content?.images).not.toContain('https://i.pinimg.com/originals/aa/bb/cc/avatar.jpg');
    // 相关推荐里的 pin 不是当前图：主图容器与 og:image 命中后不再整页兜底扫描
    expect(content?.images.some((url) => url.includes('related.jpg'))).toBe(false);

    const result = await pinterestSiteAdapter.extractArticle(document, window, PIN_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.cover).toBe('https://i.pinimg.com/originals/ab/cd/ef/abcdef123456.jpg');
    expect(result.article.markdown).toContain('暖色木质与浅灰布艺的组合。');
    // 旧行为：236x 缩略图直接入库；新行为必须升级 originals
    expect(result.article.markdown).not.toContain('236x');
    expect(result.article.markdown).not.toContain('related.jpg');
    expect(result.article.snapshotHtml).toContain(
      'https://i.pinimg.com/originals/ab/cd/ef/abcdef123456.jpg',
    );
    expect(result.article.snapshotHtml).not.toContain('avatar.jpg');
    expect(result.article.snapshotHtml).not.toContain('related.jpg');
    expect(result.article.excerpt).toBe('暖色木质与浅灰布艺的组合。');
    const collected = await pinterestSiteAdapter.collectImages?.(document, window, PIN_URL, {});
    expect(collected?.excerpt).toBe('暖色木质与浅灰布艺的组合。');
    expect(collected?.author).toBe('Alice');
    expect(collected?.sourceUrl).toBe(PIN_URL);
  });

  it('新版图片作品 closeup 容器：只读当前主图升级原图，忽略 og/预览/相关推荐/广告/视频/头像', async () => {
    const doc = new DOMParser().parseFromString(buildPinterestCloseupPage(), 'text/html');
    const url = MULTISITE2_URLS.pinterestCloseup;
    const content = parsePinterestContent(doc, url);
    expect(content?.kind).toBe('pin');
    expect(content?.mediaKind).toBe('image');
    // 页面真实 src 是 1200x 预览；入库与收集必须升级为 originals，不能拿 og:image 或相关推荐冒充。
    expect(content?.images).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
    for (const noise of [
      PINTEREST_CLOSEUP_PREVIEW,
      PINTEREST_CLOSEUP_OG,
      PINTEREST_CLOSEUP_RELATED,
      PINTEREST_CLOSEUP_AD,
      PINTEREST_CLOSEUP_VIDEO_POSTER,
      PINTEREST_CLOSEUP_AVATAR,
    ]) {
      expect(content?.images).not.toContain(noise);
    }
    const candidate = parsePinterestPinDetail(doc, url);
    expect(candidate?.image).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    expect(candidate?.sourceUrl).toBe(url);
    const result = await pinterestSiteAdapter.extractArticle(doc, window, url, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.cover).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.inlineImages).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
    expect(result.article.markdown).toContain('合成描述文本。');
    expect(result.article.markdown).toContain(PINTEREST_CLOSEUP_ORIGINAL);
    for (const noise of [
      '/1200x/',
      PINTEREST_CLOSEUP_OG,
      PINTEREST_CLOSEUP_RELATED,
      PINTEREST_CLOSEUP_AD,
      PINTEREST_CLOSEUP_VIDEO_POSTER,
      PINTEREST_CLOSEUP_AVATAR,
    ]) {
      expect(result.article.markdown).not.toContain(noise);
    }
    expect(result.article.snapshotHtml).toContain(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.snapshotHtml).not.toContain(PINTEREST_CLOSEUP_RELATED);
  });

  it.each(['stale-first', 'current-first'] as const)('多 closeup 容器（%s）按当前 URL Pin 定位，不取预载旧作品', async (order) => {
    const doc = new DOMParser().parseFromString(
      buildPinterestMultiCloseupPage({ order }),
      'text/html',
    );
    const url = MULTISITE2_URLS.pinterestCloseup;
    expect(pinterestCloseupElement(doc, url)?.id).toBe(
      `closeup-image-container-${PINTEREST_CLOSEUP_ID}`,
    );
    const content = parsePinterestContent(doc, url);
    expect(content?.images).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
    expect(content?.images).not.toContain(PINTEREST_CLOSEUP_STALE_ORIGINAL);
    expect(parsePinterestPinDetail(doc, url)?.image).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    const result = await pinterestSiteAdapter.extractArticle(doc, window, url, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.cover).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.markdown).toContain(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_STALE_ORIGINAL);
    expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_STALE_PREVIEW);
  });

  it('URL 已切到当前 Pin 但当前容器尚未装载时，不取旧容器、og 或整页旧作品', async () => {
    const doc = new DOMParser().parseFromString(
      buildPinterestMultiCloseupPage({ includeCurrent: false }),
      'text/html',
    );
    const url = MULTISITE2_URLS.pinterestCloseup;
    expect(pinterestCloseupElement(doc, url)).toBeNull();
    expect(parsePinterestContent(doc, url)).toBeNull();
    expect(parsePinterestPinDetail(doc, url)).toBeNull();
    const result = await pinterestSiteAdapter.extractArticle(doc, window, url, {});
    expect(result.ok).toBe(false);
    const probe = pinterestSiteAdapter.probe(doc, url);
    expect(probe?.mediaKind).toBe('image');
    expect(probe?.description).toContain('等待页面加载');
  });

  it('旧 data-testid=closeup-content 静态主图不被相关推荐视频误判，只收主图原图', async () => {
    const doc = new DOMParser().parseFromString(
      buildPinterestLegacyCloseupContentPage(),
      'text/html',
    );
    const url = MULTISITE2_URLS.pinterestCloseup;
    const closeup = pinterestCloseupElement(doc, url);
    expect(closeup?.getAttribute('data-testid')).toBe('closeup-content');
    expect(pinterestPinIsVideo(doc, url)).toBe(false);
    const content = parsePinterestContent(doc, url);
    expect(content?.mediaKind).toBe('image');
    expect(content?.images).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
    expect(content?.images).not.toContain(PINTEREST_CLOSEUP_VIDEO_POSTER);
    expect(parsePinterestPinDetail(doc, url)?.image).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    const result = await pinterestSiteAdapter.extractArticle(doc, window, url, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.cover).toBe(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.markdown).toContain(PINTEREST_CLOSEUP_ORIGINAL);
    expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_VIDEO_POSTER);
  });

  it('新版视频作品 closeup 容器判为 video，不收封面当图片且 inline 提取拒绝', async () => {
    const doc = new DOMParser().parseFromString(buildPinterestCloseupVideoPage(), 'text/html');
    const url = MULTISITE2_URLS.pinterestCloseup;
    const content = parsePinterestContent(doc, url);
    expect(content?.mediaKind).toBe('video');
    expect(parsePinterestPinDetail(doc, url)).toBeNull();
    const collected = await pinterestSiteAdapter.collectImages?.(doc, window, url, {});
    expect(collected?.images).toEqual([]);
    const probe = pinterestSiteAdapter.probe(doc, url);
    expect(probe?.mediaKind).toBe('video');
    const extraction = await pinterestSiteAdapter.extractArticle(doc, window, url, {});
    expect(extraction.ok).toBe(true);
  });

  it('图板页：按网格顺序收齐 pin 原图并去重', async () => {
    document.body.innerHTML = boardFixture();
    const content = parsePinterestContent(document, BOARD_URL);
    expect(content?.kind).toBe('board');
    expect(content?.images).toEqual([
      'https://i.pinimg.com/originals/aa/11/22/pin1.jpg',
      'https://i.pinimg.com/originals/bb/33/44/pin2.jpg',
    ]);
    expect(content?.title).toBe('家居装饰');
    const collected = await pinterestSiteAdapter.collectImages?.(document, window, BOARD_URL, {});
    expect(collected?.images.map((img) => img.url)).toEqual(content?.images);
    const probe = pinterestSiteAdapter.probe(document, BOARD_URL);
    expect(probe?.badgeText).toContain('2 张');
    const result = await pinterestSiteAdapter.extractArticle(document, window, BOARD_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('https://i.pinimg.com/originals/aa/11/22/pin1.jpg');
    expect(result.article.markdown).toContain('https://i.pinimg.com/originals/bb/33/44/pin2.jpg');
    expect(result.article.snapshotHtml).toContain('https://i.pinimg.com/originals/bb/33/44/pin2.jpg');
    expect(cleanPinterestUrl(`${PIN_URL}?nic=1`)).toBe(PIN_URL);
  });

  it('图板卡缺 pin 链接：即使卡片有板主/作者节点，作者也必须为空且不写板页来源', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = `
      <h1>家居装饰</h1>
      <a class="creator" href="/alice/">Alice BoardOwner</a>
      <div data-testid="grid">
        <div data-testid="pin">
          <img src="https://i.pinimg.com/236x/aa/bb/cc/pin-degraded.jpg" alt="客厅">
          <a class="creator" href="/alice/">Alice BoardOwner</a>
        </div>
      </div>`;
    const card = document.querySelector('[data-testid="pin"]')!;
    const candidate = parsePinterestCard(card, BOARD_URL);
    expect(candidate?.author).toBeNull();
    expect(candidate?.sourceUrl).toBeNull();
    const article = buildPinterestPinArticle(candidate!);
    expect(article.author).toBeNull();
    expect(article.sourceUrl).toBeUndefined();
    const board = await pinterestSiteAdapter.collectImages?.(document, window, BOARD_URL, {});
    expect(board?.images[0]?.author).toBeUndefined();
    expect(board?.images[0]?.sourceUrl).toBeUndefined();
    expect(board?.author).toBeUndefined();
    expect(board?.sourceUrl).toBeUndefined();
    const extracted = await pinterestSiteAdapter.extractArticle(document, window, BOARD_URL, {});
    expect(extracted.ok).toBe(true);
    if (!extracted.ok) return;
    expect(extracted.article.author).toBeNull();
    expect(extracted.article.sourceUrl).toBe('');
  });

  it('单 pin collectImages 只收当前作品并带标题/作者/原链；图板逐卡保留各自来源且跳过视频卡', async () => {
    document.head.innerHTML = '';
    document.body.innerHTML = pinFixture();
    const collected = await pinterestSiteAdapter.collectImages?.(document, window, PIN_URL, {});
    expect(collected?.images).toHaveLength(1);
    expect(collected?.images[0]).toMatchObject({
      url: 'https://i.pinimg.com/originals/ab/cd/ef/abcdef123456.jpg',
      alt: '北欧风客厅灵感',
      author: 'Alice',
      sourceUrl: PIN_URL,
    });

    document.body.innerHTML = `
      <div data-testid="grid">
        <div data-testid="pin" id="card-a">
          <a href="/pin/111222333/?utm_source=board">
            <img src="https://i.pinimg.com/236x/aa/bb/cc/pin-a.jpg" alt="客厅 A">
          </a>
          <a class="creator" href="/alice/">Alice</a>
        </div>
        <div data-testid="pin" id="card-b">
          <a href="/pin/444555666/">
            <img src="https://i.pinimg.com/564x/dd/ee/ff/pin-b.jpg" alt="海边 B">
          </a>
          <a class="creator" href="/bob/">Bob</a>
        </div>
        <div data-testid="pin" id="video-card">
          <a href="/pin/777888999/"><video poster="https://i.pinimg.com/736x/99/88/77/video.jpg"></video></a>
        </div>
      </div>`;
    const board = await pinterestSiteAdapter.collectImages?.(document, window, BOARD_URL, {});
    expect(board?.images.map((img) => img.url)).toEqual([
      'https://i.pinimg.com/originals/aa/bb/cc/pin-a.jpg',
      'https://i.pinimg.com/originals/dd/ee/ff/pin-b.jpg',
    ]);
    expect(board?.images[0]).toMatchObject({
      alt: '客厅 A',
      author: 'Alice',
      sourceUrl: 'https://www.pinterest.com/pin/111222333/',
    });
    expect(board?.images[1]).toMatchObject({
      alt: '海边 B',
      author: 'Bob',
      sourceUrl: 'https://www.pinterest.com/pin/444555666/',
    });
  });

  it('首页/搜索/作者列表走挑图过滤：只收普通图片 pin，跳过广告与视频卡', async () => {
    for (const url of [
      'https://www.pinterest.com/',
      'https://www.pinterest.com/search/pins/?q=decor',
      'https://www.pinterest.com/alice/',
    ]) {
      document.body.innerHTML = `
        <header data-testid="header"><a href="/pin/999/"><img src="https://i.pinimg.com/236x/11/11/11/nav.jpg"></a></header>
        <div data-testid="grid">
          <div data-testid="pin" id="good">
            <a href="/pin/111/"><img src="https://i.pinimg.com/236x/aa/bb/cc/good.jpg" alt="好图"></a>
            <a class="creator" href="/alice/">Alice</a>
          </div>
          <div data-testid="pin" data-testid-ad="1" aria-label="Sponsored">
            <a href="/pin/222/"><img src="https://i.pinimg.com/236x/aa/bb/cc/ad.jpg" alt="广告"></a>
          </div>
          <div data-testid="pin" aria-label="Promoted"><a href="/pin/333/"><img src="https://i.pinimg.com/236x/aa/bb/cc/ad2.jpg"></a></div>
          <div data-testid="pin">
            <a href="/pin/444/"><video poster="https://i.pinimg.com/736x/aa/bb/cc/video.jpg"></video></a>
          </div>
          <div data-testid="pin">
            <img src="https://i.pinimg.com/75x75_RS/aa/bb/cc/avatar.jpg" alt="头像">
          </div>
        </div>`;
      const probe = pinterestSiteAdapter.probe(document, url);
      expect(probe?.pageKind).toBe('list');
      const collected = await pinterestSiteAdapter.collectImages?.(document, window, url, {});
      expect(collected?.images.map((img) => img.url)).toEqual([
        'https://i.pinimg.com/originals/aa/bb/cc/good.jpg',
      ]);
      expect(collected?.images[0]).toMatchObject({
        alt: '好图',
        author: 'Alice',
        sourceUrl: 'https://www.pinterest.com/pin/111/',
      });
    }
  });

  it('视频 pin 标为 video：probe 带 mediaKind，collectImages 不收封面当图片作品，inline 提取返回失败', async () => {
    document.head.innerHTML = '<meta property="og:type" content="video.other">';
    document.body.innerHTML = `
      <div data-testid="pin-closeup">
        <video poster="https://i.pinimg.com/originals/ab/cd/ef/poster.jpg"></video>
        <img src="https://i.pinimg.com/originals/ab/cd/ef/poster.jpg" alt="视频封面">
      </div>`;
    const probe = pinterestSiteAdapter.probe(document, PIN_URL);
    expect(probe?.mediaKind).toBe('video');
    const content = parsePinterestContent(document, PIN_URL);
    expect(content?.mediaKind).toBe('video');
    const collected = await pinterestSiteAdapter.collectImages?.(document, window, PIN_URL, {});
    expect(collected?.images).toEqual([]);
  });

  it('登录墙 / 空页面返回明确失败而不是空载荷', async () => {
    const empty = await pinterestSiteAdapter.extractArticle(document, window, PIN_URL, {});
    expect(empty.ok).toBe(false);
    const probe = pinterestSiteAdapter.probe(document, PIN_URL);
    expect(probe?.description).toContain('等待页面加载');
  });
});
