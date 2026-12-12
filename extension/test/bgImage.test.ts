// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { prepareLiveDocumentClone } from '../src/lib/article';
import {
  BG_IMAGE_MIN_AREA,
  backgroundImageUrl,
  pickPromotableBackgroundImage,
  type BgImageCandidate,
} from '../src/lib/bgImage';

const PAGE_URL = 'https://www.kimi.com/code';
// 真实缺陷样本：kimi 首屏主视觉挂在 div 上的背景图
const KIMI_HERO_URL = 'https://statics.moonshot.cn/kimi-web/assets/desktop-marble-D4w90rXh.jpg';

function candidate(overrides: Partial<BgImageCandidate> = {}): BgImageCandidate {
  return {
    backgroundImage: `url("${KIMI_HERO_URL}")`,
    backgroundRepeat: 'no-repeat',
    backgroundSize: 'cover',
    width: 1000,
    height: 535,
    hasMediaDescendant: false,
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

  it('跳过 data:/blob:、非 http(s) 与统计像素', () => {
    expect(backgroundImageUrl('url(data:image/png;base64,AAA=)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('url(blob:https://www.kimi.com/abc)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('url(ftp://example.com/hero.jpg)', PAGE_URL)).toBeNull();
    expect(backgroundImageUrl('url(https://www.google-analytics.com/collect)', PAGE_URL)).toBeNull();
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

  it('已有媒体后代或在导航/操作区域内不提升', () => {
    expect(pickPromotableBackgroundImage(candidate({ hasMediaDescendant: true }))).toBeNull();
    expect(pickPromotableBackgroundImage(candidate({ insideSkipRegion: true }))).toBeNull();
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

describe('prepareLiveDocumentClone：背景图提升为 <img>', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.title = 'Kimi Code';
  });

  it('kimi 首屏背景图替换为 <img>，真实页面 DOM 不动', () => {
    document.body.innerHTML = `
      <main>
        <h1>Kimi Code</h1>
        <div id="hero" style='background-image: url("${KIMI_HERO_URL}"); background-size: cover'></div>
      </main>`;
    stubRect(document.getElementById('hero')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const img = clone.querySelector('img')!;
    expect(img).not.toBeNull();
    expect(img.getAttribute('src')).toBe(KIMI_HERO_URL);
    expect(img.getAttribute('width')).toBe('1000');
    expect(img.getAttribute('height')).toBe('535');
    expect(img.getAttribute('alt')).toBe('');
    expect(clone.querySelector('#hero')).toBeNull();

    // 原页面保留背景图 div，没有被插入 <img>
    expect(document.querySelector('#hero')).not.toBeNull();
    expect(document.querySelectorAll('img').length).toBe(0);
  });

  it('相对背景图地址按页面地址绝对化', () => {
    document.body.innerHTML =
      '<div id="hero" style="background-image: url(/assets/hero.jpg); background-size: cover"></div>';
    stubRect(document.getElementById('hero')!, 800, 400);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    expect(clone.querySelector('img')!.getAttribute('src')).toBe(
      'https://www.kimi.com/assets/hero.jpg',
    );
  });

  it('小于门槛 / data: 背景图不提升', () => {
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

  it('nav 内的背景图不提升，header 内的提升', () => {
    document.body.innerHTML = `
      <nav><div id="nav-bg" style="background-image: url(/assets/nav-bg.jpg); background-size: cover"></div></nav>
      <header><div id="header-bg" style="background-image: url(/assets/header-bg.jpg); background-size: cover"></div></header>`;
    stubRect(document.getElementById('nav-bg')!, 1000, 535);
    stubRect(document.getElementById('header-bg')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe('https://www.kimi.com/assets/header-bg.jpg');
    expect(clone.querySelector('#nav-bg')).not.toBeNull();
  });

  it('已有 <img> 子元素的容器不提升背景图', () => {
    document.body.innerHTML = `
      <div id="card" style="background-image: url(/assets/card-bg.jpg); background-size: cover">
        <img src="/real.jpg" alt="">
      </div>`;
    stubRect(document.getElementById('card')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe('https://www.kimi.com/real.jpg');
  });

  it('repeat + auto 平铺背景不提升', () => {
    document.body.innerHTML = `
      <div id="tile" style="background-image: url(/assets/tile.png); background-repeat: repeat; background-size: auto"></div>`;
    stubRect(document.getElementById('tile')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    expect(clone.querySelectorAll('img').length).toBe(0);
    expect(clone.querySelector('#tile')).not.toBeNull();
  });

  it('同一 URL 的多个背景图容器只提升一次', () => {
    document.body.innerHTML = `
      <div id="first" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>
      <div id="second" style="background-image: url(${KIMI_HERO_URL}); background-size: cover"></div>`;
    stubRect(document.getElementById('first')!, 1000, 535);
    stubRect(document.getElementById('second')!, 1000, 535);

    const clone = prepareLiveDocumentClone(document, window, PAGE_URL);

    const imgs = Array.from(clone.querySelectorAll('img'));
    expect(imgs.length).toBe(1);
    expect(imgs[0].getAttribute('src')).toBe(KIMI_HERO_URL);
    expect(clone.querySelector('#first')).toBeNull();
    expect(clone.querySelector('#second')).not.toBeNull();
  });
});
