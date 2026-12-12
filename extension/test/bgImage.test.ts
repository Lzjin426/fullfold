// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  extractArticleFromLiveDocument,
  prepareLiveDocument,
  prepareLiveDocumentClone,
} from '../src/lib/article';
import {
  BG_IMAGE_MEDIA_MIN_AREA,
  BG_IMAGE_MIN_AREA,
  backgroundImageUrl,
  pickPromotableBackgroundImage,
  type BgImageCandidate,
} from '../src/lib/bgImage';

const PAGE_URL = 'https://www.kimi.com/code';
// 真实缺陷样本：kimi 首屏主视觉挂在 div 上的背景图
const KIMI_HERO_URL = 'https://statics.moonshot.cn/kimi-web/assets/desktop-marble-D4w90rXh.jpg';
const KIMI_TEXT =
  'Kimi Code 是面向开发者的智能编程伙伴，支持在你的终端与编辑器里完成代码理解、补全、重构与调试。';

/** Defuddle 需要的正文长度：两段长文足以稳定命中 article 内容区。 */
function articleHtml(extra = ''): string {
  return `<article>
    <h1>Kimi Code</h1>
    <p>${KIMI_TEXT.repeat(10)}</p>
    <p>${KIMI_TEXT.repeat(10)}</p>
    ${extra}
  </article>`;
}

function extractLive() {
  const result = extractArticleFromLiveDocument(document, window);
  expect(result.ok).toBe(true);
  if (!result.ok) throw new Error(result.error);
  return result.article;
}

function candidate(overrides: Partial<BgImageCandidate> = {}): BgImageCandidate {
  return {
    backgroundImage: `url("${KIMI_HERO_URL}")`,
    backgroundRepeat: 'no-repeat',
    backgroundSize: 'cover',
    width: 1000,
    height: 535,
    hasBlockingMedia: false,
    insideSkipRegion: false,
    pageUrl: PAGE_URL,
    ...overrides,
  };
}

function stubRect(el: Element, width: number, height: number): void {
  Object.defineProperty(el, 'getBoundingClientRect', {
    configurable: true,
    value: () => ({
      width,
      height,
      top: 0,
      left: 0,
      right: width,
      bottom: height,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }),
  });
}

/** 共用的 kimi 形态页面：容器内是约 500 字文字 + 12px 小 svg + 0×0 占位 img 的假界面 DOM。 */
function kimiPageHtml(): string {
  const text = 'Kimi Code 是面向开发者的智能编程伙伴，支持在你的终端与编辑器里完成代码理解、补全、重构与调试。'.repeat(
    10,
  );
  return `
    <main>
      <h1>Kimi Code</h1>
      <div class="desktop-view" id="hero" style='background-image: url("${KIMI_HERO_URL}"); background-size: cover'>
        <div class="desktop-window">
          <svg width="12" height="12" viewBox="0 0 12 12"><circle cx="6" cy="6" r="5"></circle></svg>
          <p>${text}</p>
          <img src="/placeholder.gif" alt="">
        </div>
      </div>
      <p>正文第一段，用于验证容器保留后文字仍在。</p>
    </main>`;
}

function stubKimiPage(): void {
  stubRect(document.getElementById('hero')!, 1000, 535);
  stubRect(document.querySelector('.desktop-window svg')!, 12, 12);
  // 占位 img 不定义 rect：jsdom 默认 0×0
}

describe('backgroundImageUrl 解析', () => {
  it('解析带引号/不带引号的 url()，相对地址按页面地址绝对化', () => {
    expect(backgroundImageUrl(`url("${KIMI_HERO_URL}")`, PAGE_URL)).toBe(KIMI_HERO_URL);
    expect(backgroundImageUrl(`url('${KIMI_HERO_URL}')`, PAGE_URL)).toBe(KIMI_HERO_URL);
    expect(backgroundImageUrl(`url(${KIMI_HERO_URL})`, PAGE_URL)).toBe(KIMI_HERO_URL);
    expect(backgroundImageUrl('url(/assets/hero.jpg)', PAGE_URL)).toBe(
      'https://www.kimi.com/assets/hero.jpg',
    );
    expect(backgroundImageUrl('url(//cdn.example.com/hero.png)', PAGE_URL)).toBe(
      'https://cdn.example.com/hero.png',
    );
  });

  it('多层背景取第一个合法 http(s)：data: 纹理层被跳过，取后面的 hero', () => {
    const layers = `url("data:image/png;base64,AAA="), url("/assets/hero.jpg")`;
    expect(backgroundImageUrl(layers, PAGE_URL)).toBe('https://www.kimi.com/assets/hero.jpg');
  });

  it('全部层都是 data:/junk 时不提升', () => {
    expect(
      backgroundImageUrl(
        'url("data:image/png;base64,AAA="), url(https://www.google-analytics.com/collect)',
        PAGE_URL,
      ),
    ).toBeNull();
    expect(backgroundImageUrl('url(data:image/png;base64,AAA=)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('url(blob:https://www.kimi.com/abc)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('url(ftp://example.com/hero.jpg)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('none', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('', PAGE_URL)).toBeNull();
  });
});

describe('pickPromotableBackgroundImage 判定', () => {
  it('大尺寸内容背景图可提升', () => {
    expect(pickPromotableBackgroundImage(candidate())).toBe(KIMI_HERO_URL);
  });

  it('小于门槛不提升（宽/高/面积任一不足）', () => {
    expect(pickPromotableBackgroundImage(candidate({ width: 239 }))).toBeNull();
    expect(pickPromotableBackgroundImage(candidate({ height: 139 }))).toBeNull();
    // 300 × 150 = 45000 < 60000
    expect(
      pickPromotableBackgroundImage(
        candidate({ width: 300, height: 150, backgroundSize: 'auto' }),
      ),
    ).toBeNull();
    // 边界：240 × 250 恰好 60000，应提升
    expect(
      pickPromotableBackgroundImage(candidate({ width: 240, height: 250 })),
    ).toBe(KIMI_HERO_URL);
    expect(BG_IMAGE_MIN_AREA).toBe(60_000);
  });

  it('否决媒体或处于跳过区域时不提升', () => {
    expect(pickPromotableBackgroundImage(candidate({ hasBlockingMedia: true }))).toBeNull();
    expect(pickPromotableBackgroundImage(candidate({ insideSkipRegion: true }))).toBeNull();
    expect(BG_IMAGE_MEDIA_MIN_AREA).toBe(4_000);
  });

  it('repeat + auto 平铺纹理不提升，repeat + cover 仍提升', () => {
    expect(
      pickPromotableBackgroundImage(
        candidate({ backgroundRepeat: 'repeat', backgroundSize: 'auto' }),
      ),
    ).toBeNull();
    expect(
      pickPromotableBackgroundImage(
        candidate({ backgroundRepeat: 'repeat-x', backgroundSize: 'auto' }),
      ),
    ).toBeNull();
    expect(
      pickPromotableBackgroundImage(
        candidate({ backgroundRepeat: 'repeat', backgroundSize: 'cover' }),
      ),
    ).toBe(KIMI_HERO_URL);
    expect(
      pickPromotableBackgroundImage(
        candidate({ backgroundRepeat: 'no-repeat', backgroundSize: 'auto' }),
      ),
    ).toBe(KIMI_HERO_URL);
  });
});

describe('prepareLiveDocumentClone：背景图提升为 <img>（前置插入）', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.title = 'Kimi Code';
  });

  it('kimi 形态：容器内有文字 + 12px svg + 0×0 img 时仍插入，且容器与文字保留', () => {
    document.body.innerHTML = kimiPageHtml();
    stubKimiPage();

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const hero = clone.querySelector('#hero');
    expect(hero).not.toBeNull();
    const img = hero!.previousElementSibling as Element | null;
    expect(img?.tagName).toBe('IMG');
    expect(img!.getAttribute('src')).toBe(KIMI_HERO_URL);
    expect(img!.getAttribute('width')).toBe('1000');
    expect(img!.getAttribute('height')).toBe('535');
    expect(img!.getAttribute('alt')).toBe('');

    // 容器与内部文字原样保留
    expect(hero!.querySelector('.desktop-window')).not.toBeNull();
    expect(hero!.textContent).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    expect(hero!.textContent!.length).toBeGreaterThan(500);

    // 真实页面 DOM 不动：原 #hero 仍存在，也没被插入 hero 背景图
    expect(document.getElementById('hero')).not.toBeNull();
    expect(
      Array.from(document.querySelectorAll('img')).some(
        (el) => el.getAttribute('src') === KIMI_HERO_URL,
      ),
    ).toBe(false);
  });

  it('相对背景图地址按页面地址绝对化后插入', () => {
    document.body.innerHTML =
      '<main><div id="hero" style="background-image: url(/assets/hero.jpg); background-size: cover"></div></main>';
    stubRect(document.getElementById('hero')!, 800, 400);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const img = clone.querySelector('img')!;
    expect(img.getAttribute('src')).toBe('https://www.kimi.com/assets/hero.jpg');
    expect(clone.querySelector('#hero')).not.toBeNull();
  });

  it('小于门槛 / 全 data: 背景图不提升', () => {
    document.body.innerHTML = `
      <div id="small" style="background-image: url(/assets/small.jpg); background-size: cover"></div>
      <div id="inline" style="background-image: url(data:image/png;base64,AAA=); background-size: cover"></div>`;
    stubRect(document.getElementById('small')!, 200, 100);
    stubRect(document.getElementById('inline')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    expect(clone.querySelectorAll('img').length).toBe(0);
    expect(clone.querySelector('#small')).not.toBeNull();
    expect(clone.querySelector('#inline')).not.toBeNull();
  });

  it('容器内有 200×200 真实大图时不提升；iframe 任意尺寸都否决', () => {
    document.body.innerHTML = `
      <div id="with-img" style="background-image: url(/assets/a.jpg); background-size: cover">
        <img src="/real.jpg" alt="">
      </div>
      <div id="with-iframe" style="background-image: url(/assets/b.jpg); background-size: cover">
        <iframe src="about:blank"></iframe>
      </div>`;
    stubRect(document.getElementById('with-img')!, 1000, 535);
    stubRect(document.querySelector('#with-img img')!, 200, 200);
    stubRect(document.getElementById('with-iframe')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe('https://www.kimi.com/real.jpg');
  });

  it('nav / [role="dialog"] 内不提升，header 内的提升', () => {
    document.body.innerHTML = `
      <nav><div id="nav-bg" style="background-image: url(/assets/nav-bg.jpg); background-size: cover"></div></nav>
      <header><div id="header-bg" style="background-image: url(/assets/header-bg.jpg); background-size: cover"></div></header>
      <div role="dialog"><div id="dialog-bg" style="background-image: url(/assets/dialog-bg.jpg); background-size: cover"></div></div>`;
    stubRect(document.getElementById('nav-bg')!, 1000, 535);
    stubRect(document.getElementById('header-bg')!, 1000, 535);
    stubRect(document.getElementById('dialog-bg')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe('https://www.kimi.com/assets/header-bg.jpg');
    expect(clone.querySelector('#nav-bg')).not.toBeNull();
    expect(clone.querySelector('#dialog-bg')).not.toBeNull();
  });

  it('repeat + auto 平铺背景不提升', () => {
    document.body.innerHTML = `
      <div id="tile" style="background-image: url(/assets/tile.png); background-repeat: repeat; background-size: auto"></div>`;
    stubRect(document.getElementById('tile')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    expect(clone.querySelectorAll('img').length).toBe(0);
    expect(clone.querySelector('#tile')).not.toBeNull();
  });

  it('克隆树已有同 URL 的 <img> 时不重复提升', () => {
    document.body.innerHTML = `
      <p><img src="${KIMI_HERO_URL}" alt="已有配图"></p>
      <div id="hero" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('alt')).toBe('已有配图');
    expect(clone.querySelector('#hero')).not.toBeNull();
  });

  it('同一 URL 出现在两个可见容器时两处都插入（宁可重复也不丢）', () => {
    document.body.innerHTML = `
      <div id="first" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>
      <div id="second" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>`;
    stubRect(document.getElementById('first')!, 1000, 535);
    stubRect(document.getElementById('second')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(2);
    expect(imgs.every((img) => img.getAttribute('src') === KIMI_HERO_URL)).toBe(true);
    expect(clone.querySelector('#first')).not.toBeNull();
    expect(clone.querySelector('#second')).not.toBeNull();
  });

  it('隐藏祖先内的候选不残留 <img>', () => {
    document.body.innerHTML = `
      <div style="display: none">
        <div id="hero" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>
      </div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    expect(clone.querySelectorAll('img').length).toBe(0);
    expect(clone.querySelector('#hero')).toBeNull();
  });
});

describe('封面同款与共用纹理过滤', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('与 og:image 相同的背景封面不提升（计划卡片纹理不与封面同图）', () => {
    const coverUrl = 'https://statics.moonshot.cn/kimi-web/assets/cover.png';
    document.head.innerHTML = `<title>Kimi Code</title><meta property="og:image" content="${coverUrl}">`;
    document.body.innerHTML =
      articleHtml() +
      [1, 2, 3, 4]
        .map(
          (i) =>
            `<div id="card-${i}" style="background-image: url('${coverUrl}'); background-size: cover"></div>`,
        )
        .join('');
    for (let i = 1; i <= 4; i += 1) {
      stubRect(document.getElementById(`card-${i}`)!, 400, 240);
    }

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.bgImages).toHaveLength(4);
    expect(prepared.bgImages.every((candidate) => !candidate.inserted)).toBe(true);
    expect(prepared.doc.querySelectorAll('img').length).toBe(0);

    const article = extractLive();
    expect(article.markdown).not.toMatch(/!\[[^\]]*\]\(/);
    expect(article.html).not.toContain('<img');
  });

  it('twitter:image 封面同样过滤', () => {
    const coverUrl = 'https://cdn.example.com/cover.jpg';
    document.head.innerHTML = `<meta name="twitter:image" content="${coverUrl}">`;
    document.body.innerHTML =
      articleHtml() +
      `<div id="hero" style="background-image: url('${coverUrl}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.bgImages).toHaveLength(1);
    expect(prepared.bgImages[0].inserted).toBe(false);
    expect(prepared.doc.querySelectorAll('img').length).toBe(0);
  });

  it('4 个兄弟容器共用非封面纹理时全部不提升', () => {
    const textureUrl = 'https://statics.moonshot.cn/kimi-web/assets/card-texture.png';
    document.body.innerHTML =
      articleHtml() +
      [1, 2, 3, 4]
        .map(
          (i) =>
            `<div id="card-${i}" style="background-image: url('${textureUrl}'); background-size: cover"></div>`,
        )
        .join('');
    for (let i = 1; i <= 4; i += 1) {
      stubRect(document.getElementById(`card-${i}`)!, 400, 240);
    }

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.bgImages).toHaveLength(4);
    expect(prepared.bgImages.every((candidate) => !candidate.inserted)).toBe(true);
    expect(prepared.doc.querySelectorAll('img').length).toBe(0);

    const article = extractLive();
    expect(article.markdown).not.toMatch(/!\[[^\]]*\]\(/);
  });

  it('同一 URL 只出现 1 个容器时照常提升', () => {
    const textureUrl = 'https://statics.moonshot.cn/kimi-web/assets/hero-texture.png';
    document.body.innerHTML =
      articleHtml() +
      `<div id="hero" style="background-image: url('${textureUrl}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.bgImages).toHaveLength(1);
    expect(prepared.bgImages[0].inserted).toBe(true);
    expect(prepared.doc.querySelectorAll('img').length).toBe(1);
  });
});

describe('无图文章补页首主视觉', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('kimi 形态：正文无图时把正文区外的大背景图补到页首，且只出现一次', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml()}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    expect(article.markdown.startsWith(`![](${KIMI_HERO_URL})`)).toBe(true);
    expect(article.markdown.split(KIMI_HERO_URL).length - 1).toBe(1);
    expect(article.markdown).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    expect(article.html).toContain(`src="${KIMI_HERO_URL}"`);
    expect(article.html).toContain('width="1000"');
    expect(article.html).toContain('height="535"');
    expect(article.inlineImages).toContain(KIMI_HERO_URL);
  });

  it('文章本身已有 <img> 时不再补页首主视觉', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml('<p><img src="/inline.jpg" width="800" height="600" alt="正文图"></p>')}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    expect(article.markdown).toMatch(/!\[[^\]]*\]\(.*inline\.jpg/);
    expect(article.markdown).not.toContain(KIMI_HERO_URL);
    expect(article.html).not.toContain(KIMI_HERO_URL);
  });

  it('最大候选面积低于 200_000 时不补', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml()}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    // 500 × 380 = 190000，超过背景图提升门槛但不足页首主视觉门槛
    stubRect(document.getElementById('hero')!, 500, 380);

    const article = extractLive();
    expect(article.markdown).not.toMatch(/!\[[^\]]*\]\(/);
    expect(article.html).not.toContain('<img');
    // 快照链路仍会把页面背景图收进下载清单，这里只断言正文没有被补图。
  });
});
