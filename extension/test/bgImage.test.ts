// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import {
  DECORATIVE_MOCK_IMAGE_SELECTOR,
  DECORATIVE_MOCK_SELECTOR,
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

function stubKimiPage(width = 1000, height = 535): void {
  stubRect(document.getElementById('hero')!, width, height);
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
    // 500 × 380 = 190000：低于页首主视觉门槛，按普通候选前置插入。
    stubKimiPage(500, 380);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const hero = clone.querySelector('#hero');
    expect(hero).not.toBeNull();
    const img = hero!.previousElementSibling as Element | null;
    expect(img?.tagName).toBe('IMG');
    expect(img!.getAttribute('src')).toBe(KIMI_HERO_URL);
    expect(img!.getAttribute('width')).toBe('500');
    expect(img!.getAttribute('height')).toBe('380');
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

  it('页首主视觉（1000×535）不插入克隆 DOM，候选与容器文字保留', () => {
    document.body.innerHTML = kimiPageHtml();
    stubKimiPage();

    const prepared = prepareLiveDocument(document, window, PAGE_URL);

    expect(prepared.heroImage?.url).toBe(KIMI_HERO_URL);
    expect(prepared.heroImage?.width).toBe(1000);
    expect(prepared.heroImage?.height).toBe(535);
    // 主视觉刻意不插入：插进去会把所在容器带进正文。
    expect(prepared.bgImages).toHaveLength(1);
    expect(prepared.bgImages[0].inserted).toBe(false);
    // 克隆里只剩页面原有的 0×0 占位图，没有主视觉。
    expect(prepared.doc.querySelectorAll('img').length).toBe(1);
    expect(prepared.doc.querySelector(`img[src="${KIMI_HERO_URL}"]`)).toBeNull();
    expect(prepared.doc.querySelector('#hero')).not.toBeNull();
    expect(prepared.doc.querySelector('#hero')!.textContent).toContain('Kimi Code 是面向开发者的智能编程伙伴');
  });

  it('相对背景图地址按页面地址绝对化后插入', () => {
    document.body.innerHTML =
      '<main><div id="hero" style="background-image: url(/assets/hero.jpg); background-size: cover"></div></main>';
    stubRect(document.getElementById('hero')!, 500, 380);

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
    // 400 × 240 = 96000：低于页首主视觉门槛，按普通候选插入。
    stubRect(document.getElementById('header-bg')!, 400, 240);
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

  it('同一 URL 出现在两个可见容器：主视觉只跳过一张，另一张照常插入', () => {
    document.body.innerHTML = `
      <div id="first" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>
      <div id="second" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>`;
    stubRect(document.getElementById('first')!, 1000, 535);
    stubRect(document.getElementById('second')!, 1000, 535);

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    const clone = prepared.doc;

    // 面积并列时第一张成为页首主视觉（不插入），第二张照常前置插入。
    expect(prepared.heroImage?.url).toBe(KIMI_HERO_URL);
    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe(KIMI_HERO_URL);
    expect(clone.querySelector('#first')).not.toBeNull();
    expect(clone.querySelector('#second')).not.toBeNull();
  });

  it('hero 与普通候选并存时只跳过 hero，其余候选仍前置插入', () => {
    document.body.innerHTML = `
      <div id="hero" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>
      <div id="card" style="background-image: url(/assets/card.jpg); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);
    stubRect(document.getElementById('card')!, 400, 240);

    const prepared = prepareLiveDocument(document, window, PAGE_URL);

    expect(prepared.heroImage?.url).toBe(KIMI_HERO_URL);
    const imgs = Array.from(prepared.doc.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe('https://www.kimi.com/assets/card.jpg');
    expect(prepared.bgImages.find((candidate) => candidate.url === KIMI_HERO_URL)?.inserted).toBe(false);
    expect(prepared.bgImages.find((candidate) => candidate.url === 'https://www.kimi.com/assets/card.jpg')?.inserted).toBe(true);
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
    // 500 × 380 = 190000：低于页首主视觉门槛，按普通候选插入。
    stubRect(document.getElementById('hero')!, 500, 380);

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

  it('顶部假界面 header 的文字不泄漏：主视觉不插入克隆，正文零图时补到开头', () => {
    const bodyText =
      'Kimi Code is an intelligent coding companion for developers, helping you understand, complete, refactor and debug code in your terminal and editor.';
    // 真实缺陷形态：首屏是带背景大图的假界面 header，里面是 mockup 的 UI 文案。
    // 主视觉若插进这个 header，Defuddle 的 header 删除规则（不含 img 才删）失效，
    // 假界面文字会整块漏进正文。
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `
      <main>
        <header>
          <div class="stage" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover">
            <div class="frame">
              <span>New chat</span><span>Introduce yourself</span><span>landing-page</span><span>Type a message</span>
            </div>
          </div>
        </header>
        <h1>Kimi Code</h1>
        <p>${bodyText}</p><p>${bodyText}</p><p>${bodyText}</p><p>${bodyText}</p>
      </main>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    expect(article.markdown.startsWith(`![](${KIMI_HERO_URL})`)).toBe(true);
    expect(article.markdown.split(KIMI_HERO_URL).length - 1).toBe(1);
    expect(article.markdown).toContain('intelligent coding companion');
    expect(article.markdown).not.toContain('Type a message');
    expect(article.markdown).not.toContain('landing-page');
    expect(article.text).not.toContain('Type a message');
    expect(article.text).not.toContain('landing-page');
    expect(article.html).toContain(`src="${KIMI_HERO_URL}"`);

    // 主视觉从未进克隆文档：Defuddle 看不到这块区域里的图片。
    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.heroImage?.url).toBe(KIMI_HERO_URL);
    expect(prepared.doc.querySelectorAll('img').length).toBe(0);
  });

  it('文章本身已有 <img> 时不再补页首主视觉', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml('<p><img src="/inline.jpg" width="800" height="600" alt="正文图"></p>')}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    // 主视觉既不会插进克隆文档，也不会在正文已有图时被补进去。
    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.heroImage?.url).toBe(KIMI_HERO_URL);
    expect(prepared.doc.querySelector(`img[src="${KIMI_HERO_URL}"]`)).toBeNull();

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

/** kimi 英文版真实形态：正文前有一棵用 div 画出来的「假桌面 App 界面」，无 aria-hidden/inert。 */
function kimiMockupPageHtml(): string {
  return `
    <main>
      <div class="desktop-view">
        <div class="desktop-window">
          <div class="desktop-window-dom">
            <div class="desktop-mock">
              <div class="mock-sidebar"><div class="mock-row">Introduce yourself</div></div>
              <div class="mock-main">
                <div class="mock-thread"><span class="mock-chip">landing-page</span></div>
                <div class="mock-composer">Type a message…</div>
              </div>
            </div>
          </div>
        </div>
      </div>
      ${articleHtml()}
    </main>`;
}

describe('装饰性假界面 mockup 剔除', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('kimi 形态：.desktop-mock 假界面树整棵剔除，占位文案不进正文，正文段落保留', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = kimiMockupPageHtml();

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    // 预处理后的克隆文档里已无任何 mock 容器与占位文案
    expect(prepared.doc.querySelectorAll(DECORATIVE_MOCK_SELECTOR)).toHaveLength(0);
    const cloneText = prepared.doc.body.textContent ?? '';
    expect(cloneText).not.toContain('Type a message');
    expect(cloneText).not.toContain('Introduce yourself');
    expect(cloneText).not.toContain('landing-page');

    const article = extractLive();
    for (const word of ['Type a message', 'Introduce yourself', 'landing-page']) {
      expect(article.markdown, `markdown 不应包含：${word}`).not.toContain(word);
      expect(article.html, `html 不应包含：${word}`).not.toContain(word);
      expect(article.text, `text 不应包含：${word}`).not.toContain(word);
    }
    // 正常 article 正文完整保留
    expect(article.markdown).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    expect(article.html).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    expect(article.text).toContain('Kimi Code 是面向开发者的智能编程伙伴');
  });

  it('大小写变体 class="MockPanel" 同样被剔除', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `<main>
      <div class="MockPanel"><div>Introduce yourself</div><div>landing-page</div></div>
      ${articleHtml()}
    </main>`;

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.doc.querySelector('.MockPanel')).toBeNull();
    expect(prepared.doc.body.textContent).not.toContain('Introduce yourself');

    const article = extractLive();
    expect(article.markdown).not.toContain('Introduce yourself');
    expect(article.text).not.toContain('landing-page');
    expect(article.markdown).toContain('Kimi Code 是面向开发者的智能编程伙伴');
  });

  it('不误杀：类名不含 mock 的正常正文容器原样保留', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `<main>
      <div class="article-body"><section class="content"><p>正常正文容器里的段落，必须原样保留。</p></section></div>
      <div class="desktop-mock"><div>Type a message…</div></div>
      ${articleHtml()}
    </main>`;

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.doc.querySelector('.article-body')).not.toBeNull();
    expect(prepared.doc.body.textContent).toContain('正常正文容器里的段落，必须原样保留。');
    expect(prepared.doc.querySelector('.desktop-mock')).toBeNull();

    const article = extractLive();
    expect(article.markdown).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    expect(article.text).not.toContain('Type a message');
  });

  it('mock 树内的 CSS 背景图不进入 bgImages / heroImage 候选', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml()}
      <div class="desktop-view">
        <div class="desktop-mock">
          <div id="mock-hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>
        </div>
      </div>
      <div id="card" style="background-image: url('/assets/card.jpg'); background-size: cover"></div>`;
    // mock 内的背景图即使达到页首主视觉门槛（1000×535）也不收集
    stubRect(document.getElementById('mock-hero')!, 1000, 535);
    // mock 外的正常候选照常收集并前置插入（400×240 低于主视觉门槛）
    stubRect(document.getElementById('card')!, 400, 240);

    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.bgImages.map((candidate) => candidate.url)).toEqual([
      'https://www.kimi.com/assets/card.jpg',
    ]);
    expect(prepared.bgImages[0].inserted).toBe(true);
    expect(prepared.heroImage).toBeNull();
    expect(prepared.doc.querySelector('#mock-hero')).toBeNull();
    expect(prepared.doc.querySelector(`img[src="${KIMI_HERO_URL}"]`)).toBeNull();

    const article = extractLive();
    expect(article.markdown).not.toContain(KIMI_HERO_URL);
    expect(article.html).not.toContain(KIMI_HERO_URL);
  });
});

/** kimi.com/code 英文版真实形态（按真实 DOM 裁剪）：没有 article/main，正文由 section 拼装。 */
const KIMI_MOCK_IMAGE_URL = 'https://statics.moonshot.cn/kimi-web/assets/desktop-mock-en-Bp--WSqP.png';

function kimiLandingPageHtml(): string {
  return `
  <div class="kimi-code-page">
    <header class="kfc-header"><nav class="kfc-nav"><a class="kfc-logo" href="/code">Kimi Code</a></nav></header>
    <section class="kfc-banner">
      <div class="banner-content">
        <p class="banner-text">K3 will be retired from the Kimi Code Plan on 2026-12-18 at 20:00 (UTC+8). Please switch models before then.</p>
        <p class="banner-cta">Learn More</p>
      </div>
    </section>
    <section class="kfc-hero">
      <div class="kfc-hero-content">
        <h1 class="kfc-hero-title">Kimi Code</h1>
        <p class="kfc-hero-subtitle">Kimi Code is now available on desktop, CLI, and IDE plugins — engineered to drop into any dev workflow, answer faster and more reliably, and get programming tasks done in record time</p>
      </div>
    </section>
    <section class="kfc-install-section"><button class="main-button"><span>Install CLI</span></button></section>
    <section class="kfc-feature-section">
      <div class="feature-tabs-section">
        <h2 class="section-title">One subscription, code anywhere</h2>
        <div class="tabs-container">
          <div class="tabs-switcher">
            <div class="tab-item active">Desktop</div><div class="tab-item">Terminal</div><div class="tab-item">IDE</div>
          </div>
          <div class="content-display">
            <div class="content-wrapper desktop">
              <div class="desktop-view">
                <div class="desktop-window">
                  <img class="desktop-window-img" src="${KIMI_MOCK_IMAGE_URL}" alt="">
                  <div class="desktop-window-dom">
                    <div class="desktop-mock">
                      <div class="mock">
                        <div class="rail">New chat Search Sessions landing-page Introduce yourself</div>
                        <div class="thread">Hero copy polish 26m Competitor page research 1h Refactor the capture pipeline</div>
                        <div class="composer">Type a message</div>
                      </div>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
    <section class="kfc-pricing-section">
      <h2 class="kfc-pricing-title">Kimi Code is available in the following plans</h2>
      <p class="kfc-pricing-subtitle">K3 available on Plus plans and above</p>
      <div class="pricing-plans">
        <div class="plan">
          <h3>Plus</h3><p class="plan-tag">Efficiency upgrade</p>
          <p class="plan-price">¥ 79 / month ¥99</p><p class="plan-billing">Billed annually ¥948</p>
          <p class="plan-desc">Regularly refreshed usage quotas with multi-device login, allowing you to share your plan across devices and work efficiently on multiple projects</p>
        </div>
        <div class="plan">
          <h3>Max</h3><p class="plan-tag">Premium mode</p>
          <p class="plan-price">¥ 559 / month ¥699</p><p class="plan-billing">Billed annually ¥6,708</p>
          <p class="plan-desc">Generous credits for everyday work and intensive development</p>
        </div>
        <div class="plan">
          <h3>Ultra</h3><p class="plan-tag">Ultimate empowerment</p>
          <p class="plan-price">¥ 1,119 / month ¥1,399</p><p class="plan-billing">Billed annually ¥13,428</p>
          <p class="plan-desc">Our highest credit allowance for complex projects and large codebases</p>
        </div>
      </div>
      <p class="kfc-pricing-footer">Purchase any of the above plans to also get other Kimi membership benefits</p>
    </section>
    <footer class="kfc-footer"><div class="footer-container">
      <a href="/">Kimi</a> <a href="/code">Kimi Code</a> <a href="/pricing">Pricing</a>
    </footer>
  </div>`;
}

describe('kimi 落地页形态回归（假界面剔除 + 误删救援）', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('假界面剔除后 hero 副标题与 feature 标题仍在，泄漏词与产品截图清零', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = kimiLandingPageHtml();

    const article = extractLive();
    // Defuddle 的 partial selector 按类名子串（hero-、tabs-）误删 hero / feature 区块；
    // 首次结果偏少时必须关掉 partial selectors 重跑，把被误删的正常文案救回来。
    expect(article.markdown).toContain('Kimi Code is now available on desktop');
    expect(article.markdown).toContain('One subscription, code anywhere');
    expect(article.markdown).toContain('Premium mode');
    expect(article.markdown).toContain('will be retired');
    for (const word of ['Type a message', 'Introduce yourself', 'landing-page']) {
      expect(article.markdown, `markdown 不应包含：${word}`).not.toContain(word);
      expect(article.html, `html 不应包含：${word}`).not.toContain(word);
      expect(article.text, `text 不应包含：${word}`).not.toContain(word);
    }
    // 假界面产品截图（desktop-mock-en.png）是装饰，不进正文；
    // 整页快照清单仍会收它（快照保留完整页面，属于既有设计）。
    expect(article.markdown).not.toContain('desktop-mock-en');
    expect(article.html).not.toContain('desktop-mock-en');
    expect(article.markdown.match(/!\[[^\]]*\]\(/g) ?? []).toHaveLength(0);

    // 预处理克隆里 mock 树与产品截图都被删除
    const prepared = prepareLiveDocument(document, window, PAGE_URL);
    expect(prepared.doc.querySelectorAll(DECORATIVE_MOCK_SELECTOR)).toHaveLength(0);
    expect(prepared.doc.querySelectorAll(DECORATIVE_MOCK_IMAGE_SELECTOR)).toHaveLength(0);
    expect(prepared.doc.body.textContent).not.toContain('Type a message');
  });

  it('有 <article> 的语义文章页不触发落地页救援，partial selectors 照常清噪', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml()}
      <div class="sidebar"><p>Newsletter subscribe form for the archive</p></div>`;
    const article = extractLive();
    expect(article.markdown).toContain('Kimi Code 是面向开发者的智能编程伙伴');
    // 救援若误触发（关掉 partial selectors），侧栏噪声会整块灌进正文。
    expect(article.markdown).not.toContain('Newsletter subscribe form');
    expect(article.text).not.toContain('Newsletter subscribe form');
  });
});

/**
 * 真实缺陷：kimi.com/code 用户变体把与 og:image 同 URL 的透明占位图在正文重复 3 次，
 * 扩展端「正文有图就不补 hero」被占位图骗过，用户既没有大图又有 3 个空框。
 * 修复：封面同款引用先剔除，再基于过滤结果判断是否补页首主视觉。
 */
describe('正文封面同款图去重', () => {
  const COVER_URL = 'https://example.com/placeholder.png';
  const INLINE_URL = 'https://example.com/photo.jpg';

  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '';
  });

  it('用户变体：封面同款图只保留正文首图，hero 补到正文开头', () => {
    document.head.innerHTML = `<title>Kimi Code</title><meta property="og:image" content="${COVER_URL}">`;
    document.body.innerHTML = `${articleHtml(
      [1, 2, 3]
        .map(() => `<p><img src="${COVER_URL}" width="120" height="64" alt=""></p>`)
        .join(''),
    )}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    // 阅读器头部不渲染 item.cover：正文首图必须留给读者，只清掉重复的两处。
    expect(article.markdown.split(COVER_URL).length - 1).toBe(1);
    expect(article.html.split(COVER_URL).length - 1).toBe(1);
    // 剩下的小尺寸占位图不算内容图，hero 补到开头且只出现一次。
    expect(article.markdown.startsWith(`![](${KIMI_HERO_URL})`)).toBe(true);
    expect(article.markdown.split(KIMI_HERO_URL).length - 1).toBe(1);
    expect(article.html).toContain(`src="${KIMI_HERO_URL}"`);
    expect(article.markdown.match(/!\[[^\]]*\]\(/g) ?? []).toHaveLength(2);
    // 删图不能吞掉段落之间的空行（原有空行必须保留）。
    expect((article.markdown.match(/\n\n/g) ?? []).length).toBeGreaterThanOrEqual(2);
    // 快照仍会保留整页（含占位图），正文下载清单以 hero 打头；占位图由核心落库时兜底丢弃。
    expect(article.inlineImages).toContain(KIMI_HERO_URL);
    // 扩展端封面仍按页面元数据给 og:image，全透明由核心兜底识别后丢弃。
    expect(article.cover).toBe(COVER_URL);
  });

  it('与封面不同 URL 的正常配图原样保留，正文有图时不补 hero', () => {
    document.head.innerHTML = `<title>Kimi Code</title><meta property="og:image" content="${COVER_URL}">`;
    document.body.innerHTML = `${articleHtml(`
      <p><img src="${COVER_URL}" width="120" height="64" alt=""></p>
      <p><img src="${INLINE_URL}" width="800" height="600" alt="正文配图"></p>
    `)}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    // 封面同款首图保留（读者能看到），只删重复引用。
    expect(article.markdown.split(COVER_URL).length - 1).toBe(1);
    expect(article.html.split(COVER_URL).length - 1).toBe(1);
    expect(article.markdown).toContain(INLINE_URL);
    expect(article.html).toContain(INLINE_URL);
    expect(article.inlineImages).toContain(INLINE_URL);
    // 正文还有一张正常配图，hero 不补。
    expect(article.markdown).not.toContain(KIMI_HERO_URL);
    expect(article.html).not.toContain(KIMI_HERO_URL);
  });

  it('无封面时正文同款图一律保留', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = articleHtml(
      [1, 2, 3]
        .map(() => `<p><img src="${COVER_URL}" width="120" height="64" alt=""></p>`)
        .join(''),
    );

    const article = extractLive();
    expect(article.markdown.split(COVER_URL).length - 1).toBe(3);
    expect(article.html.split(COVER_URL).length - 1).toBe(3);
    // 无元数据封面时兜底封面取正文首图，但正文引用不删。
    expect(article.cover).toBe(COVER_URL);
    expect(article.inlineImages).toContain(COVER_URL);
  });

  it('无封面且正文只有小尺寸装饰图时，hero 仍补到开头（透明占位图不能挡住补位）', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml(
      [1, 2, 3]
        .map(() => `<p><img src="${COVER_URL}" width="120" height="64" alt=""></p>`)
        .join(''),
    )}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    // 120×64 的小图不算正文内容图：hero 补到开头，小图引用保留（透明与否由核心落库兜底）。
    expect(article.markdown.startsWith(`![](${KIMI_HERO_URL})`)).toBe(true);
    expect(article.markdown.split(KIMI_HERO_URL).length - 1).toBe(1);
    expect(article.markdown.split(COVER_URL).length - 1).toBe(3);
    expect(article.html).toContain(`src="${KIMI_HERO_URL}"`);
  });

  it('正文 <img> 缺尺寸属性时保守视为有图，不补 hero', () => {
    document.head.innerHTML = '<title>Kimi Code</title>';
    document.body.innerHTML = `${articleHtml('<p><img src="/inline.jpg" alt="正文图"></p>')}
      <div class="desktop-view" id="hero" style="background-image: url('${KIMI_HERO_URL}'); background-size: cover"></div>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const article = extractLive();
    expect(article.markdown).not.toContain(KIMI_HERO_URL);
    expect(article.html).not.toContain(KIMI_HERO_URL);
  });
});
