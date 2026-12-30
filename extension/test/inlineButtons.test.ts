// @vitest-environment jsdom
/**
 * 页内一键按钮底座与三站注入回归：
 * - 共用 Fullfold 原标线稿 SVG / 三态反馈 / X 三主题 / 隔离 Shadow DOM；
 * - X 操作栏书签左侧、仅当前 article、已保存去重、折叠提示、超时可关闭；
 * - Unsplash 照片详情与瀑布流卡片；小红书笔记操作栏收藏星标右侧与瀑布流卡片；
 * - 设置总开关 + 分站开关默认开启、持久化、关闭即刻移除；
 * - MutationObserver 重渲染 / 虚拟列表不重复注入、每条仅 1 个按钮。
 */
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  INLINE_BRAND_CREASE_D,
  INLINE_BRAND_SHEET_D,
  detectInlineSite,
  detectInlineTheme,
  type InlineSite,
} from '../src/lib/inlineClip';
import {
  INLINE_SAVE_ENABLED_KEY,
  INLINE_SITE_ENABLED_KEYS,
  SAVE_REQUEST_TIMEOUT_MS,
  inlineSettingsFrom,
  inlineSiteEnabled,
} from '../src/lib/contentSettings';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import { runInlineExtraction } from '../src/lib/inlineExtract';
import type { InlineButtonHandle } from '../src/content/inlineButton';
import {
  handleInlineStorageChange,
  installInlineButtons,
  scanInlineButtons,
  uninstallInlineButtons,
} from '../src/content/inlineButtons';
import {
  MULTISITE2_URLS,
  PINTEREST_CLOSEUP_AD,
  PINTEREST_CLOSEUP_ID,
  PINTEREST_CLOSEUP_OG,
  PINTEREST_CLOSEUP_ORIGINAL,
  PINTEREST_CLOSEUP_PREVIEW,
  PINTEREST_CLOSEUP_RELATED,
  PINTEREST_CLOSEUP_STALE_ID,
  PINTEREST_CLOSEUP_STALE_ORIGINAL,
  PINTEREST_CLOSEUP_STALE_PREVIEW,
  PINTEREST_CLOSEUP_VIDEO_POSTER,
  buildPinterestCloseupPage,
  buildPinterestCloseupVideoPage,
  buildPinterestLegacyCloseupContentPage,
  buildPinterestMultiCloseupPage,
} from './capture-quality/multisite2-fixtures';

const sent: Array<Record<string, unknown>> = [];
let stored: Record<string, unknown> = {};
let storageListeners: Set<(...args: unknown[]) => void> = new Set();
let sendReply:
  | Record<string, unknown>
  | ((message: Record<string, unknown>) => Record<string, unknown> | Promise<Record<string, unknown>>) = {
  ok: true,
  outcome: 'saved',
};
let sendGate: Promise<void> | null = null;

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        if (sendGate) await sendGate;
        return typeof sendReply === 'function' ? await sendReply(message) : sendReply;
      },
      onMessage: { addListener: () => undefined, removeListener: () => undefined },
    },
    storage: {
      local: {
        get: async (keys?: unknown) => {
          if (Array.isArray(keys)) {
            const picked: Record<string, unknown> = {};
            for (const key of keys) if (key in stored) picked[String(key)] = stored[String(key)];
            return picked;
          }
          return { ...stored };
        },
        set: async (values: Record<string, unknown>) => {
          Object.assign(stored, values);
        },
      },
      onChanged: {
        addListener: (fn: (...args: unknown[]) => void) => storageListeners.add(fn),
        removeListener: (fn: (...args: unknown[]) => void) => storageListeners.delete(fn),
      },
    },
  });
}

function rafPolyfill(): void {
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(Date.now()), 0);
    return 1;
  });
}

function xTweetMarkup(id: string, text: string): string {
  return `
    <article data-testid="tweet" id="${id}">
      <div data-testid="User-Name"><span>Alice</span><span>@alice</span></div>
      <a href="/alice/status/${id.replace(/[^0-9]/g, '') || '1'}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
      <div data-testid="tweetText">${text}</div>
      <div role="group" class="x-actions">
        <div class="slot"><button data-testid="reply">回复</button></div>
        <div class="slot"><button data-testid="retweet">转发</button></div>
        <div class="slot"><button data-testid="like">喜欢</button></div>
        <div class="slot"><button data-testid="bookmark">书签</button></div>
        <div class="slot"><button data-testid="share">分享</button></div>
      </div>
    </article>`;
}

function xHome(): void {
  document.body.innerHTML = `<main data-testid="primaryColumn">
    ${xTweetMarkup('tweet-100', '第一条推文正文')}
    ${xTweetMarkup('tweet-200', '第二条推文正文')}
  </main>`;
}

function hosts(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-fullfold-inline-host]'));
}

function buttonOf(host: Element): HTMLButtonElement {
  const btn = host.shadowRoot?.querySelector<HTMLButtonElement>('.ff-inline-btn');
  if (!btn) throw new Error('missing inline button');
  return btn;
}

function shadowToastText(): string {
  return (
    document.getElementById('fullfold-content-root')?.shadowRoot?.textContent ?? ''
  );
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  sent.length = 0;
  stored = {};
  storageListeners = new Set();
  sendReply = { ok: true, outcome: 'saved' };
  sendGate = null;
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  document.body.className = '';
  document.body.removeAttribute('style');
  delete document.documentElement.dataset.theme;
  installChrome();
  rafPolyfill();
});

afterEach(() => {
  uninstallInlineButtons();
  document.getElementById('fullfold-content-root')?.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  document.body.className = '';
  document.body.removeAttribute('style');
  delete document.documentElement.dataset.theme;
});

describe('共用页内按钮底座', () => {
  it('使用 Fullfold 正式折角标志单色线稿 SVG，位于隔离 Shadow DOM', async () => {
    const mod = await import('../src/content/inlineButton');
    const onClick = vi.fn();
    const handle: InlineButtonHandle = mod.createInlineButton({
      site: 'x',
      kind: 'x-tweet',
      variant: 'x-action',
      target: document.body,
      onClick,
    });
    document.body.append(handle.host);
    expect(handle.host.shadowRoot).not.toBeNull();
    expect(handle.host.getAttribute('data-fullfold-inline-host')).not.toBeNull();
    expect(handle.host.getAttribute('data-fullfold-inline')).toBe('x');
    expect(handle.host.getAttribute('data-ff-state')).toBe('idle');
    expect(handle.host.getAttribute('data-ff-theme')).toBe('light');
    const svg = handle.host.shadowRoot!.querySelector('svg.ff-mark');
    expect(svg?.getAttribute('viewBox')).toBe('56 56 400 400');
    expect(svg?.querySelector('.ff-sheet')?.getAttribute('d')).toBe(INLINE_BRAND_SHEET_D);
    expect(svg?.querySelector('.ff-crease')?.getAttribute('d')).toBe(INLINE_BRAND_CREASE_D);
    // 样式隔离：Shadow DOM 内部带品牌 hover / saved / spinner 规则，页面无法污染。
    const css = handle.host.shadowRoot!.querySelector('style')?.textContent ?? '';
    expect(css).toContain('.ff-inline-btn');
    expect(css).toContain('ff-spin');
    expect(css).toContain('[data-state="saved"]');
    expect(css).not.toContain('body.');
  });

  it('三态反馈 + 主题属性切换 + 不向页面冒泡点击 / 键盘保留原生焦点', async () => {
    const mod = await import('../src/content/inlineButton');
    const onClick = vi.fn();
    const handle = mod.createInlineButton({
      site: 'x',
      kind: 'x-tweet',
      variant: 'x-action',
      target: document.body,
      onClick,
    });
    document.body.append(handle.host);
    const btn = buttonOf(handle.host);
    expect(btn.type).toBe('button');
    expect(handle.state()).toBe('idle');
    expect(btn.getAttribute('aria-label')).toContain('剪藏到 Fullfold');
    expect(btn.querySelector('.ff-spinner')).not.toBeNull();

    handle.setState('busy');
    expect(handle.state()).toBe('busy');
    expect(handle.host.getAttribute('data-ff-state')).toBe('busy');
    expect(btn.getAttribute('aria-label')).toContain('正在保存');

    handle.setState('saved');
    expect(btn.getAttribute('aria-label')).toContain('已保存到 Fullfold');
    expect(handle.host.getAttribute('data-ff-state')).toBe('saved');

    handle.setTheme('dim');
    expect(handle.host.getAttribute('data-ff-theme')).toBe('dim');
    handle.setTheme('black');
    expect(handle.host.getAttribute('data-ff-theme')).toBe('black');

    const pageDocClick = vi.fn();
    document.addEventListener('click', pageDocClick);
    // 键盘快捷键不应穿透到页面；原生 button 仍可聚焦/回车触发。
    const pageKeydown = vi.fn();
    document.addEventListener('keydown', pageKeydown);
    handle.setState('idle');
    btn.click();
    btn.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, composed: true }));
    expect(pageDocClick).not.toHaveBeenCalled();
    expect(pageKeydown).not.toHaveBeenCalled();
    expect(onClick).toHaveBeenCalledTimes(1);
    expect(onClick).toHaveBeenCalledWith(handle);
    expect(btn.tabIndex).toBe(0);
  });

  it('共用品牌线稿路径与供应商常量来自单一真相源', async () => {
    const mod = await import('../src/lib/inlineClip');
    expect(mod.INLINE_BRAND_SHEET_D).toBe(INLINE_BRAND_SHEET_D);
    expect(mod.INLINE_BRAND_CREASE_D).toBe(INLINE_BRAND_CREASE_D);
    expect(mod.detectInlineSite('https://x.com/home')).toBe('x');
    expect(mod.detectInlineSite('https://twitter.com/alice/status/1')).toBe('x');
    expect(mod.detectInlineSite('https://unsplash.com/photos/x')).toBe('unsplash');
    expect(mod.detectInlineSite('https://www.xiaohongshu.com/explore/1')).toBe('xiaohongshu');
    expect(mod.detectInlineSite('https://example.com/')).toBeNull();
  });
});

describe('X 推文操作栏注入与点击', () => {
  it('评论尾部横排与书签同级，长文失败原位重试并锁定目标', async () => {
    xHome();
    const article = document.querySelector('#tweet-100')!;
    const group = article.querySelector('.x-actions')!;
    group.innerHTML = `<button>回复</button><div class="flex shrink-0 items-center">
      <button>其他</button><div class="slot"><div class="contents"><button data-testid="bookmark">书签</button></div></div>
      <button data-testid="share">分享</button></div>`;
    article.insertAdjacentHTML('afterbegin', '<a class="group/article-card" href="/alice/status/123456789">Article</a>');
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    scanInlineButtons();
    const host = hosts()[0]!;
    expect(host.nextElementSibling).toBe(group.querySelector('.slot'));
    expect(host.parentElement).toBe(group.querySelector('.flex'));
    expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    sendReply = () => ({ ok: false, error: 'unavailable' });
    buttonOf(host).click();
    expect(buttonOf(host).getAttribute('aria-label')).toBe('正在剪藏全文');
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('idle'));
    expect(sent[0]).toMatchObject({ xArticleUrl: 'https://x.com/alice/status/123456789' });
    sendReply = () => ({ ok: true, outcome: 'saved' });
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    expect(sent).toHaveLength(2);
  });

  it('每条推文仅在书签按钮左侧注入 1 个按钮，点击只标记当前 article', async () => {
    xHome();
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    const list = hosts();
    expect(list).toHaveLength(2);
    for (const article of Array.from(document.querySelectorAll('article'))) {
      const group = article.querySelector('.x-actions')!;
      const bookmarkSlot = article.querySelector('[data-testid="bookmark"]')!.parentElement!;
      const host = article.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
      expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
      expect(Array.from(group.children).indexOf(host)).toBe(
        Array.from(group.children).indexOf(bookmarkSlot) - 1,
      );
      expect(host.nextElementSibling).toBe(bookmarkSlot);
      expect(buttonOf(host)).not.toBeNull();
    }

    let marker: Element | null = null;
    sendReply = () => {
      marker = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    const second = document.querySelector<HTMLElement>('#tweet-200')!;
    const host = second.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    const message = sent[0]!;
    expect(message.type).toBe(MSG_INLINE_CAPTURE);
    expect(message.site).toBe('x');
    expect(message.kind).toBe('x-tweet');
    expect(typeof message.token).toBe('string');
    expect(marker).toBe(second);
    expect(document.querySelector('#tweet-100')!.hasAttribute('data-fullfold-inline-target')).toBe(false);
    expect(document.querySelector('[data-fullfold-inline-target]')).toBeNull();
    expect(second.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    expect(shadowToastText()).toContain('已保存到 Fullfold');
  });

  it('已保存态再次点击提示去重；后台返回 exists 时同样进入已保存态', async () => {
    xHome();
    sendReply = { ok: true, outcome: 'exists' };
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    const host = document.querySelector<HTMLElement>('#tweet-100 [data-fullfold-inline-host]')!;
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    expect(shadowToastText()).toContain('已在库中，未重复保存');
    expect(sent).toHaveLength(1);
    buttonOf(host).click();
    await flush();
    expect(sent).toHaveLength(1);
    expect(shadowToastText()).toContain('已在库中，未重复保存');
  });

  it('折叠提示与超时：错误可关闭、按钮不永久卡在 busy', async () => {
    xHome();
    sendReply = {
      ok: false,
      outcome: 'failed',
      detail: '内容已折叠，请点进原帖后一键收全',
    };
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    const host = document.querySelector<HTMLElement>('#tweet-100 [data-fullfold-inline-host]')!;
    buttonOf(host).click();
    await vi.waitFor(() => expect(shadowToastText()).toContain('内容已折叠，请点进原帖后一键收全'));
    expect(host.getAttribute('data-ff-state')).toBe('idle');
    const root = document.getElementById('fullfold-content-root')!.shadowRoot!;
    const close = root.querySelector<HTMLButtonElement>('.ff-toast-close');
    expect(close).not.toBeNull();
    expect(close!.getAttribute('aria-label')).toBe('关闭');

    // 发送永不回包：28s 硬超时退出 busy、给可关闭错误提示，并可重新尝试。
    vi.useFakeTimers();
    sendReply = () => new Promise<Record<string, unknown>>(() => undefined);
    sent.length = 0;
    buttonOf(host).click();
    await vi.advanceTimersByTimeAsync(0);
    expect(host.getAttribute('data-ff-state')).toBe('busy');
    expect(sent).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(SAVE_REQUEST_TIMEOUT_MS);
    expect(host.getAttribute('data-ff-state')).toBe('idle');
    expect(shadowToastText()).toContain('超时');
    expect(root.querySelector('.ff-toast-close')).not.toBeNull();
  });

  it('自动适配 X 浅色 / Dim / 纯黑三套主题', async () => {
    xHome();
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    const host = document.querySelector<HTMLElement>('#tweet-100 [data-fullfold-inline-host]')!;
    expect(host.getAttribute('data-ff-theme')).toBe('light');

    document.body.className = 'dim';
    scanInlineButtons();
    expect(host.getAttribute('data-ff-theme')).toBe('dim');

    document.body.className = 'black';
    scanInlineButtons();
    expect(host.getAttribute('data-ff-theme')).toBe('black');

    document.body.className = '';
    document.body.style.backgroundColor = '#15202b';
    scanInlineButtons();
    expect(host.getAttribute('data-ff-theme')).toBe('dim');

    const doc = new DOMParser().parseFromString(
      '<!doctype html><html><body class="black"></body></html>',
      'text/html',
    );
    expect(detectInlineTheme('x', doc, window)).toBe('black');
    expect(detectInlineSite('https://x.com/home')).toBe('x');
  });

  it('MutationObserver 重挂载 / 虚拟列表回收不重复注入，每条仍仅 1 个', async () => {
    document.body.innerHTML = '<main data-testid="primaryColumn"></main>';
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    const main = document.querySelector('main')!;
    // 模拟滚动 50+ 屏：分批插入推文，并反复重写已有推文的操作栏。
    for (let batch = 0; batch < 5; batch += 1) {
      for (let i = 0; i < 12; i += 1) {
        const id = `tweet-${batch * 12 + i + 1}`;
        main.insertAdjacentHTML('beforeend', xTweetMarkup(id, `第 ${id} 条正文`));
      }
      await flush();
      await flush();
    }
    await vi.waitFor(() => {
      expect(document.querySelectorAll('article')).toHaveLength(60);
      expect(hosts()).toHaveLength(60);
    });
    for (const article of Array.from(document.querySelectorAll('article'))) {
      expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    }

    // 模拟 X 虚拟列表复用同一 article 节点但整块重写操作栏。
    const recycled = document.querySelector<HTMLElement>('article')!;
    recycled.querySelector('.x-actions')!.remove();
    recycled.insertAdjacentHTML(
      'beforeend',
      `<div role="group" class="x-actions"><div class="slot"><button data-testid="bookmark">书签</button></div></div>`,
    );
    await vi.waitFor(() => {
      const fresh = recycled.querySelectorAll('[data-fullfold-inline-host]');
      expect(fresh).toHaveLength(1);
    });
    // 再额外插入一次相同按钮节点（重复 mutation）也不叠加。
    await flush();
    expect(recycled.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    expect(hosts()).toHaveLength(60);
  });
});

describe('Unsplash 与小红书注入', () => {
  it('Unsplash 照片详情页操作区（下载前）与瀑布流悬停角标', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route" id="photo-scope">
        <div class="tools row">
          <span class="author">Sam Lee</span>
          <button data-act="heart">喜欢</button>
          <button data-act="down" class="download">Download free</button>
        </div>
        <img width="4000" height="3000" alt="山"
          src="https://images.unsplash.com/photo-detail-Bkci_8qcdvQ?w=2000">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/snow-Bkci_8qcdvQ',
    });
    const detailHost = hosts()[0]!;
    expect(detailHost.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-photo');
    expect(detailHost.parentElement?.classList.contains('tools')).toBe(true);
    expect(detailHost.nextElementSibling?.classList.contains('download')).toBe(true);
    expect(detailHost.shadowRoot!.textContent).toContain('收原图');
    buttonOf(detailHost).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({ type: MSG_INLINE_CAPTURE, site: 'unsplash', kind: 'unsplash-photo' });
    await vi.waitFor(() => expect(detailHost.getAttribute('data-ff-state')).toBe('saved'));
    expect(detailHost.shadowRoot!.textContent).toContain('已保存');
    expect(shadowToastText()).toContain('已保存无裁切原图');

    uninstallInlineButtons();
    document.getElementById('fullfold-content-root')?.remove();
    document.body.innerHTML = `
      <main>
        <figure data-testid="asset-grid-masonry-figure" id="fig-a">
          <a href="/photos/a-9P5xjNzkoGU"><img src="https://images.unsplash.com/photo-a-9P5xjNzkoGU?w=800" alt="A"></a>
          <figcaption>A</figcaption>
          <a href="/@alice">Alice</a>
        </figure>
        <figure data-testid="asset-grid-masonry-figure" id="fig-b">
          <a href="/photos/b-ABCDEFGHIJK"><img src="https://images.unsplash.com/photo-b-ABCDEFGHIJK?w=800" alt="B"></a>
        </figure>
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/s/photos/mountain',
    });
    const cards = hosts();
    expect(cards).toHaveLength(2);
    const cardHost = document.querySelector<HTMLElement>('#fig-a [data-fullfold-inline-host]')!;
    expect(cardHost.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-card');
    expect(cardHost.getAttribute('data-ff-visible')).toBe('false');
    const fig = document.querySelector<HTMLElement>('#fig-a')!;
    expect(fig.style.position).toBe('relative');
    fig.dispatchEvent(new MouseEvent('mouseenter'));
    expect(cardHost.getAttribute('data-ff-visible')).toBe('true');
    fig.dispatchEvent(new MouseEvent('mouseleave'));
    expect(cardHost.getAttribute('data-ff-visible')).toBe('false');
    let markedCard: Element | null = null;
    sendReply = () => {
      markedCard = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    buttonOf(cardHost).click();
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]).toMatchObject({ type: MSG_INLINE_CAPTURE, site: 'unsplash', kind: 'unsplash-card' });
    expect(markedCard).toBe(fig);
  });

  it('Unsplash 详情页真实容器未出现不注入；容器出现或切换后始终仅 1 个且位置正确', async () => {
    document.body.innerHTML = `
      <header><img src="https://images.unsplash.com/photo-logo-brand?w=200" alt="logo"></header>
      <main id="search-main">
        <figure data-testid="asset-grid-masonry-figure" id="old-card">
          <a href="/photos/other-OTHERID12345"><img src="https://images.unsplash.com/photo-other?w=800" alt="other"></a>
        </figure>
      </main>
      <div role="dialog" id="cookie-dialog"><p>Cookie 同意</p></div>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/snow-Bkci_8qcdvQ',
    });
    // 没有真实照片容器：不向 header / body / 搜索列表注入。
    expect(hosts()).toHaveLength(0);
    scanInlineButtons();
    expect(hosts()).toHaveLength(0);

    const modal = document.createElement('div');
    modal.setAttribute('data-testid', 'photo-modal');
    modal.innerHTML = `
      <div class="tools"><button data-act="down">Download</button></div>
      <img src="https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?w=1600" alt="Snow">`;
    document.body.append(modal);
    await vi.waitFor(() => expect(hosts()).toHaveLength(1));
    const firstHost = hosts()[0]!;
    expect(firstHost.closest('[data-testid="photo-modal"]')).toBe(modal);
    expect(firstHost.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-photo');
    expect(firstHost.nextElementSibling?.getAttribute('data-act')).toBe('down');

    // 旧容器仍 connected，但新 scope 出现：旧 handle 必须回收，不能残留 2 个按钮。
    const nextModal = document.createElement('div');
    nextModal.setAttribute('data-testid', 'photo-modal');
    nextModal.innerHTML = `
      <div class="tools"><button data-act="down">Download next</button></div>
      <img src="https://images.unsplash.com/photo-next-ABCDEF?w=1600" alt="Next">`;
    document.body.insertBefore(nextModal, modal);
    scanInlineButtons();
    expect(hosts()).toHaveLength(1);
    const nextHost = hosts()[0]!;
    expect(nextHost.closest('[data-testid="photo-modal"]')).toBe(nextModal);
    expect(nextHost.nextElementSibling?.textContent).toContain('Download next');
    expect(modal.querySelector('[data-fullfold-inline-host]')).toBeNull();

    nextModal.remove();
    scanInlineButtons();
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]!.closest('[data-testid="photo-modal"]')).toBe(modal);

    modal.remove();
    scanInlineButtons();
    expect(hosts()).toHaveLength(0);
  });

  it('Unsplash 详情页同一容器切换下一张照片：saved 重置 idle，点击保存新目标', async () => {
    document.body.innerHTML = `
      <div data-testid="photo-modal" id="photo-modal">
        <div class="tools"><button data-act="down">Download</button></div>
        <img id="main-photo" src="https://images.unsplash.com/photo-a-AAAAAA?w=1600" alt="A">
      </div>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/first-AAAAAA',
    });
    const host = hosts()[0]!;
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    expect(host.shadowRoot!.textContent).toContain('已保存');
    sent.length = 0;

    // 同一 scope 节点切换到下一张照片（SPA 原地换内容）：key 变化必须清掉上一张的已保存态。
    document.querySelector('#main-photo')!.setAttribute(
      'src',
      'https://images.unsplash.com/photo-b-BBBBBB?w=1600',
    );
    scanInlineButtons('https://unsplash.com/photos/second-BBBBBB');
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]).toBe(host);
    expect(host.getAttribute('data-ff-state')).toBe('idle');
    expect(host.shadowRoot!.textContent).toContain('收原图');

    let marked: Element | null = null;
    sendReply = (message) => {
      marked = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved', received: message.pageUrl };
    };
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'unsplash',
      kind: 'unsplash-photo',
      pageUrl: 'https://unsplash.com/photos/second-BBBBBB',
    });
    expect(marked).toBe(document.querySelector('#photo-modal'));
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
  });

  it('首页悬停、弹层与返回列表只使用当前作品的入口', async () => {
    document.body.innerHTML = `<main><figure><a href="/photos/night-7AdnJ27e8qE">
      <img src="https://images.unsplash.com/photo-1234-abcdef"></a>
      <a href="/photos/7AdnJ27e8qE/download">Download</a></figure></main>`;
    await installInlineButtons({ listenStorage: false, url: 'https://unsplash.com/' });
    const card = document.querySelector('figure')!;
    card.dispatchEvent(new MouseEvent('mouseenter'));
    expect(hosts()[0]?.getAttribute('data-ff-visible')).toBe('true');
    document.body.insertAdjacentHTML('beforeend', `<div role="dialog"></div><div role="dialog">
      <div><a id="current" aria-label="Download" href="/photos/7AdnJ27e8qE/download?force=true"></a></div>
      <img src="https://images.unsplash.com/photo-1234-abcdef"></div>`);
    scanInlineButtons('https://unsplash.com/photos/night-7AdnJ27e8qE');
    expect(document.querySelector('#current')?.previousElementSibling?.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-photo');
    scanInlineButtons('https://unsplash.com/');
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]?.parentElement).toBe(card);
  });

  it('本地化 /zh/photos 与 /premium_photo/ 详情页正常注入；首页与本地化首页识别为列表', async () => {
    expect(detectInlineSite('https://unsplash.com/zh/photos/snow-Bkci_8qcdvQ')).toBe('unsplash');
    expect(detectInlineSite('https://unsplash.com/premium_photo/premium-ABCDEF')).toBe('unsplash');
    expect(detectInlineSite('https://unsplash.com/premium_photo-ABCDEF')).toBe('unsplash');
    expect(detectInlineSite('https://unsplash.com/')).toBe('unsplash');
    expect(detectInlineSite('https://unsplash.com/zh/')).toBe('unsplash');

    for (const url of [
      'https://unsplash.com/zh/photos/snow-Bkci_8qcdvQ',
      'https://unsplash.com/premium_photo/premium-ABCDEF',
    ]) {
      uninstallInlineButtons();
      document.getElementById('fullfold-content-root')?.remove();
      document.body.innerHTML = `
        <main data-testid="photos-route">
          <div class="tools"><button data-act="down">Download</button></div>
          <img src="https://images.unsplash.com/photo-premium-ABCDEF?w=2000" alt="Localized">
        </main>`;
      await installInlineButtons({ listenStorage: false, url });
      expect(hosts()).toHaveLength(1);
      expect(hosts()[0]!.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-photo');
      expect(hosts()[0]!.parentElement?.classList.contains('tools')).toBe(true);
    }
  });

  it('Unsplash 卡片在 React 重写 style 后重新扫描恢复 relative 定位且不叠加按钮', async () => {
    document.body.innerHTML = `
      <main>
        <figure data-testid="asset-grid-masonry-figure" id="fig-a">
          <a href="/photos/a-9P5xjNzkoGU"><img src="https://images.unsplash.com/photo-a-9P5xjNzkoGU?w=800" alt="A"></a>
        </figure>
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/s/photos/mountain',
    });
    const fig = document.querySelector<HTMLElement>('#fig-a')!;
    expect(fig.style.position).toBe('relative');
    expect(hosts()).toHaveLength(1);
    fig.style.position = '';
    scanInlineButtons();
    expect(fig.style.position).toBe('relative');
    expect(hosts()).toHaveLength(1);
  });

  it('中文详情页顶部操作排：只有中文文案/aria 也能注入到「下载」旁，不落到 header 末尾', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="photo-header">
          <div class="actions">
            <button type="button" aria-label="收藏"><svg aria-hidden="true"></svg></button>
            <button type="button" aria-label="添加到收藏夹">+</button>
            <button type="button">编辑图像</button>
            <div class="download-split">
              <button type="button">下载</button>
              <button type="button" aria-label="选择下载尺寸">▾</button>
            </div>
          </div>
        </header>
        <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    const host = hosts()[0]!;
    expect(hosts()).toHaveLength(1);
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('unsplash-photo');
    expect(host.parentElement?.className).toBe('download-split');
    expect(host.nextElementSibling?.textContent).toBe('下载');
    expect(host.closest('header')?.contains(host)).toBe(true);
    expect(host.parentElement?.className).not.toContain('photo-header');
    // 点击保存仍走既有 Unsplash 详情 payload。
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'unsplash',
      kind: 'unsplash-photo',
      pageUrl: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
  });

  it('中文详情页仅 aria-label（下载图片/下载原图）与多语言下载语义均能定位', async () => {
    const cases = [
      { aria: '下载图片', label: 'zh-图片' },
      { aria: '下载原图', label: 'zh-原图' },
      { aria: 'Télécharger', label: 'fr' },
      { aria: 'Descargar imagen', label: 'es' },
      { aria: 'Herunterladen', label: 'de' },
    ];
    for (const item of cases) {
      uninstallInlineButtons();
      document.getElementById('fullfold-content-root')?.remove();
      document.body.innerHTML = `
        <main data-testid="photos-route">
          <header class="photo-header">
            <div class="actions">
              <button type="button" aria-label="收藏">★</button>
              <button type="button">编辑图像</button>
              <button type="button" class="dl" aria-label="${item.aria}"><svg aria-hidden="true"></svg></button>
            </div>
          </header>
          <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
        </main>`;
      await installInlineButtons({
        listenStorage: false,
        url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
      });
      const host = hosts()[0];
      expect(host, item.label).toBeDefined();
      expect(hosts()).toHaveLength(1);
      expect(host!.nextElementSibling?.getAttribute('aria-label'), item.label).toBe(item.aria);
      expect(host!.parentElement?.className).toBe('actions');
    }
  });

  it('中文详情页下载按钮仅 SVG 图标（无文本/aria/title/testid/href）时按操作排结构注入', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="photo-header">
          <div class="actions">
            <button type="button" aria-label="收藏">★</button>
            <button type="button" aria-label="添加到收藏夹">+</button>
            <button type="button">编辑图像</button>
            <div class="download-split">
              <button type="button" class="icon-download"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3v12"></path></svg></button>
              <button type="button" aria-label="选择下载尺寸">▾</button>
            </div>
          </div>
        </header>
        <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    const host = hosts()[0]!;
    expect(hosts()).toHaveLength(1);
    expect(host.parentElement?.className).toBe('download-split');
    expect(host.nextElementSibling?.className).toBe('icon-download');
    expect(host.closest('.actions')).not.toBeNull();
  });

  it('中文详情页仅 SVG 图标且无尺寸下拉时，从「编辑图像」结构定位下载按钮', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="photo-header">
          <div class="actions">
            <button type="button" aria-label="收藏">★</button>
            <button type="button">编辑图像</button>
            <button type="button" class="icon-download"><svg viewBox="0 0 24 24" aria-hidden="true"></svg></button>
          </div>
        </header>
        <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    const host = hosts()[0]!;
    expect(hosts()).toHaveLength(1);
    expect(host.parentElement?.className).toBe('actions');
    expect(host.nextElementSibling?.className).toBe('icon-download');
  });

  it('导航/页脚/相关照片卡片的下载链接不被误选，中文主下载按钮优先', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <nav><a href="/download">下载应用</a></nav>
        <figure data-testid="asset-grid-masonry-figure">
          <a href="/photos/other-OTHERID12345/download?force=true" aria-label="下载" data-testid="non-sponsored-photo-download-button">相关下载</a>
          <img src="https://images.unsplash.com/photo-other-OTHERID12345?w=800" alt="相关">
        </figure>
        <header class="photo-header">
          <div class="actions">
            <button type="button" aria-label="收藏">★</button>
            <button type="button">编辑图像</button>
            <button type="button" class="main-dl" aria-label="下载">下载</button>
          </div>
        </header>
        <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
        <footer><a href="/download">Download</a></footer>
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    const host = hosts()[0]!;
    expect(hosts()).toHaveLength(1);
    expect(host.parentElement?.className).toBe('actions');
    expect(host.nextElementSibling?.className).toBe('main-dl');
    expect(host.closest('nav')).toBeNull();
    expect(host.closest('footer')).toBeNull();
    expect(host.closest('figure')).toBeNull();
  });

  it('旧版英文锚点仍优先命中；真实动作排未出现时不向 header/主图首尾乱塞', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="site-header"><nav><a href="/download">Download app</a></nav></header>
        <img src="https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000" alt="山">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    expect(hosts()).toHaveLength(0);
    scanInlineButtons();
    expect(hosts()).toHaveLength(0);

    // 动作排水合后才注入到 Download free 左侧（旧版英文锚点保持原行为）。
    const header = document.querySelector<HTMLElement>('.site-header')!;
    const actions = document.createElement('div');
    actions.className = 'actions';
    actions.innerHTML = `
      <button type="button">Edit image</button>
      <button type="button" data-act="down" class="download">Download free</button>`;
    header.insertAdjacentElement('afterend', actions);
    await vi.waitFor(() => expect(hosts()).toHaveLength(1));
    const host = hosts()[0]!;
    expect(host.parentElement).toBe(actions);
    expect(host.nextElementSibling?.textContent).toBe('Download free');
  });

  it('水合：主图 src 与中文操作排后到时经 MutationObserver 补齐，且不重复注入', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="photo-header"><div class="actions"></div></header>
        <img id="main-photo" alt="山">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/landscape-photography-of-mountains-OUtc-eJ9fHw',
    });
    expect(hosts()).toHaveLength(0);

    // 先水合中文操作排（此时主图无 Unsplash src，scope 还不成立）。
    const actions = document.querySelector<HTMLElement>('.actions')!;
    actions.innerHTML = `
      <button type="button" aria-label="收藏">★</button>
      <button type="button">编辑图像</button>
      <button type="button" class="main-dl">下载</button>`;
    await flush();
    scanInlineButtons();
    expect(hosts()).toHaveLength(0);

    // 主图通过 src 属性水合（非 childList）：仍需重扫注入。
    const img = document.getElementById('main-photo') as HTMLImageElement;
    img.setAttribute('src', 'https://images.unsplash.com/photo-detail-OUtc-eJ9fHw?w=2000');
    await vi.waitFor(() => expect(hosts()).toHaveLength(1));
    expect(hosts()[0]!.parentElement).toBe(actions);
    expect(hosts()[0]!.nextElementSibling?.className).toBe('main-dl');

    // 多次无关 mutation / 重渲染同一操作排：始终仅 1 个 host，仍贴在下载前。
    actions.insertAdjacentHTML('beforeend', '<button type="button">分享</button>');
    actions.insertAdjacentHTML('beforeend', '<button type="button">信息</button>');
    await flush();
    scanInlineButtons();
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]!.nextElementSibling?.className).toBe('main-dl');

    // 下载按钮被 React 替换后重排到新位置：唯一 host 跟着移动，不残留旧位置。
    const oldBtn = actions.querySelector('.main-dl')!;
    oldBtn.remove();
    const newBtn = document.createElement('button');
    newBtn.type = 'button';
    newBtn.className = 'main-dl-v2';
    newBtn.textContent = '下载原图';
    actions.prepend(newBtn);
    await vi.waitFor(() => expect(hosts()[0]!.nextElementSibling).toBe(newBtn));
    expect(hosts()).toHaveLength(1);
    expect(actions.querySelectorAll('[data-fullfold-inline-host]').length).toBe(1);
  });

  it('SPA 切换下一张中文照片：key 重置且单一 host 不残留，切换图集后回收详情按钮', async () => {
    document.body.innerHTML = `
      <main data-testid="photos-route">
        <header class="photo-header">
          <div class="actions">
            <button type="button" aria-label="收藏">★</button>
            <button type="button">编辑图像</button>
            <button type="button" class="dl-a">下载</button>
          </div>
        </header>
        <img id="main-photo" src="https://images.unsplash.com/photo-a-AAAAAA?w=2000" alt="A">
      </main>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://unsplash.com/photos/first-AAAAAA',
    });
    const host = hosts()[0]!;
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    sent.length = 0;
    expect(host.nextElementSibling?.className).toBe('dl-a');

    // SPA 切换：同一 scope 原地换图 + 新操作排（中文），key 变化重置已保存态。
    const img = document.getElementById('main-photo')!;
    img.setAttribute('src', 'https://images.unsplash.com/photo-b-BBBBBB?w=2000');
    const actions = document.querySelector<HTMLElement>('.actions')!;
    actions.innerHTML = `
      <button type="button" aria-label="收藏">★</button>
      <button type="button">编辑图像</button>
      <button type="button" class="dl-b">下载</button>`;
    scanInlineButtons('https://unsplash.com/photos/second-BBBBBB');
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]!.getAttribute('data-ff-state')).toBe('idle');
    expect(hosts()[0]!.nextElementSibling?.className).toBe('dl-b');
    expect(actions.querySelectorAll('[data-fullfold-inline-host]').length).toBe(1);

    buttonOf(hosts()[0]!).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'unsplash',
      kind: 'unsplash-photo',
      pageUrl: 'https://unsplash.com/photos/second-BBBBBB',
    });

    // 切到图集：详情按钮必须回收，不残留旧 host。
    scanInlineButtons('https://unsplash.com/s/photos/mountain');
    expect(hosts().filter((h) => h.getAttribute('data-fullfold-inline-kind') === 'unsplash-photo')).toHaveLength(0);
  });

  it('小红书详情页收藏星标右侧与瀑布流卡片悬停注入', async () => {
    const NOTE_ID = '64f1a2b3c4d5e6f708091a2b';
    document.body.innerHTML = `
      <div class="note-detail-mask">
        <div class="note-container" id="note">
          <div id="detail-title">周末去山里</div>
          <div id="detail-desc"><span class="note-text">正文</span></div>
          <div class="row actions">
            <button data-act="heart" title="喜欢">喜欢</button>
            <button data-act="star" title="收藏">收藏</button>
            <button data-act="comment" title="评论">评论</button>
          </div>
        </div>
      </div>`;
    await installInlineButtons({
      listenStorage: false,
      url: `https://www.xiaohongshu.com/explore/${NOTE_ID}`,
    });
    const host = hosts()[0]!;
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('xhs-note');
    const star = document.querySelector('[data-act="star"]')!;
    expect(star.nextElementSibling).toBe(host);
    expect(host.parentElement?.classList.contains('actions')).toBe(true);
    let markedNote: Element | null = null;
    let sentToken = '';
    sendReply = (message) => {
      sentToken = String(message.token ?? '');
      markedNote = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({ type: MSG_INLINE_CAPTURE, site: 'xiaohongshu', kind: 'xhs-note' });
    expect(sentToken.length).toBeGreaterThan(2);
    expect(markedNote).toBe(document.querySelector('#note'));

    uninstallInlineButtons();
    document.getElementById('fullfold-content-root')?.remove();
    document.body.innerHTML = `
      <div class="feeds-container">
        <section class="note-item" id="card-a">
          <a class="cover" href="/explore/${NOTE_ID}"><img src="https://sns-webpic-qc.xhscdn.com/a.jpg" alt="A"></a>
          <div class="title">卡片 A</div>
        </section>
        <section class="note-item" id="card-b">
          <a class="cover" href="/explore/bbbbbbbbbbbbbbbbbbbbbbbb"><img src="https://sns-webpic-qc.xhscdn.com/b.jpg" alt="B"></a>
          <div class="title">卡片 B</div>
        </section>
      </div>`;
    await installInlineButtons({
      listenStorage: false,
      url: 'https://www.xiaohongshu.com/explore',
    });
    expect(hosts()).toHaveLength(2);
    const cardHost = document.querySelector<HTMLElement>('#card-a [data-fullfold-inline-host]')!;
    expect(cardHost.getAttribute('data-fullfold-inline-kind')).toBe('xhs-card');
    const card = document.querySelector<HTMLElement>('#card-a')!;
    card.dispatchEvent(new MouseEvent('mouseenter'));
    expect(cardHost.getAttribute('data-ff-visible')).toBe('true');
    let markedCard: Element | null = null;
    sendReply = () => {
      markedCard = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    buttonOf(cardHost).click();
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]).toMatchObject({ type: MSG_INLINE_CAPTURE, site: 'xiaohongshu', kind: 'xhs-card' });
    expect(markedCard).toBe(card);
  });

  it('小红书详情页同一容器切换下一则笔记：saved 重置 idle，点击保存新目标；scope 切换仅留 1 个', async () => {
    const OLD_ID = '64f1a2b3c4d5e6f708091a2b';
    const NEW_ID = '64f1a2b3c4d5e6f708091a2c';
    document.body.innerHTML = `
      <div class="note-detail-mask">
        <div class="note-container" id="note">
          <div id="detail-title">旧笔记</div>
          <div class="row actions">
            <button data-act="star" title="收藏">收藏</button>
          </div>
        </div>
      </div>`;
    await installInlineButtons({
      listenStorage: false,
      url: `https://www.xiaohongshu.com/explore/${OLD_ID}`,
    });
    const host = hosts()[0]!;
    expect(host.getAttribute('data-fullfold-inline-kind')).toBe('xhs-note');
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    sent.length = 0;

    // 同一容器节点换到下一则笔记（URL 的 noteId 变化）：必须清掉上一则的已保存态。
    scanInlineButtons(`https://www.xiaohongshu.com/explore/${NEW_ID}`);
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]).toBe(host);
    expect(host.getAttribute('data-ff-state')).toBe('idle');

    let marked: Element | null = null;
    sendReply = (message) => {
      marked = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved', received: message.pageUrl };
    };
    buttonOf(host).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      type: MSG_INLINE_CAPTURE,
      site: 'xiaohongshu',
      kind: 'xhs-note',
      pageUrl: `https://www.xiaohongshu.com/explore/${NEW_ID}`,
    });
    expect(marked).toBe(document.querySelector('#note'));
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));

    // 详情容器切换（旧容器仍 connected）：旧 handle 回收，只剩新容器内 1 个按钮。
    const nextMask = document.createElement('div');
    nextMask.className = 'note-detail-mask';
    const nextNote = document.createElement('div');
    nextNote.className = 'note-container';
    nextNote.id = 'note-next';
    nextNote.innerHTML = `
      <div id="detail-title">新容器笔记</div>
      <div class="row actions"><button data-act="star" title="收藏">收藏</button></div>`;
    nextMask.append(nextNote);
    document.body.prepend(nextMask);
    scanInlineButtons(`https://www.xiaohongshu.com/explore/${NEW_ID}`);
    expect(hosts()).toHaveLength(1);
    expect(hosts()[0]!.closest('#note-next')).toBe(nextNote);
    expect(document.querySelector('#note [data-fullfold-inline-host]')).toBeNull();
  });
});

describe('页内一键按钮设置开关', () => {
  it('默认总开关与十一站开关开启；单站关闭可独立判定', () => {
    const defaults = inlineSettingsFrom({});
    expect(defaults).toEqual({
      enabled: true,
      sites: {
        x: true,
        unsplash: true,
        xiaohongshu: true,
        github: true,
        pinterest: true,
        bilibili: true,
        wechat: true,
        zhihu: true,
        jike: true,
        telegram: true,
        substack: true,
      },
    });
    expect(inlineSiteEnabled(defaults, 'x')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'github')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'zhihu')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'jike')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'telegram')).toBe(true);
    expect(inlineSiteEnabled(defaults, 'substack')).toBe(true);
    const offX = inlineSettingsFrom({ [INLINE_SITE_ENABLED_KEYS.x]: false });
    expect(offX.enabled).toBe(true);
    expect(inlineSiteEnabled(offX, 'x')).toBe(false);
    expect(inlineSiteEnabled(offX, 'unsplash')).toBe(true);
    expect(inlineSiteEnabled(offX, 'xiaohongshu')).toBe(true);
    expect(inlineSiteEnabled(offX, 'github')).toBe(true);
    const offAll = inlineSettingsFrom({ [INLINE_SAVE_ENABLED_KEY]: false });
    expect(offAll.enabled).toBe(false);
    expect(inlineSiteEnabled(offAll, 'x')).toBe(false);
    expect(inlineSiteEnabled(offAll, 'github')).toBe(false);
    expect(inlineSettingsFrom({ [INLINE_SITE_ENABLED_KEYS.x]: false, [INLINE_SITE_ENABLED_KEYS.unsplash]: false }).sites).toEqual({
      x: false,
      unsplash: false,
      xiaohongshu: true,
      github: true,
      pinterest: true,
      bilibili: true,
      wechat: true,
      zhihu: true,
      jike: true,
      telegram: true,
      substack: true,
    });
  });

  it('默认安装真实注册 chrome.storage.onChanged，开关变化立即移除/恢复注入 DOM，卸载后解绑', async () => {
    xHome();
    await installInlineButtons({ url: 'https://x.com/home' });
    expect(hosts()).toHaveLength(2);
    expect(storageListeners.size).toBe(1);
    const listener = [...storageListeners][0]!;

    listener(
      {
        [INLINE_SITE_ENABLED_KEYS.x]: { oldValue: true, newValue: false },
      },
      'local',
    );
    expect(hosts()).toHaveLength(0);
    listener(
      {
        [INLINE_SITE_ENABLED_KEYS.x]: { oldValue: false, newValue: true },
      },
      'local',
    );
    await vi.waitFor(() => expect(hosts()).toHaveLength(2));
    // 其它存储键或 session 区域变化不误触页内按钮。
    listener({ 'Fullfold.bridgeToken': { newValue: 'x' } }, 'local');
    listener({ [INLINE_SAVE_ENABLED_KEY]: { newValue: false } }, 'session');
    expect(hosts()).toHaveLength(2);

    uninstallInlineButtons();
    expect(storageListeners.size).toBe(0);
    expect(hosts()).toHaveLength(0);
  });

  it('总开关关闭立即移除已注入 DOM，重开立即恢复；分站关闭只移除对应站点', async () => {
    xHome();
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    expect(hosts()).toHaveLength(2);

    handleInlineStorageChange(
      { [INLINE_SAVE_ENABLED_KEY]: { oldValue: true, newValue: false } },
      'local',
    );
    expect(hosts()).toHaveLength(0);
    expect(document.querySelectorAll('[data-fullfold-inline-target]')).toHaveLength(0);

    handleInlineStorageChange(
      { [INLINE_SAVE_ENABLED_KEY]: { oldValue: false, newValue: true } },
      'local',
    );
    await vi.waitFor(() => expect(hosts()).toHaveLength(2));

    handleInlineStorageChange(
      { [INLINE_SITE_ENABLED_KEYS.x]: { oldValue: true, newValue: false } },
      'local',
    );
    expect(hosts()).toHaveLength(0);

    handleInlineStorageChange(
      { [INLINE_SITE_ENABLED_KEYS.x]: { oldValue: false, newValue: true } },
      'local',
    );
    await vi.waitFor(() => expect(hosts()).toHaveLength(2));
  });

  it('分站开关隔离：X 关闭不影响 Unsplash 与小红书', async () => {
    const start = async (site: InlineSite, url: string) => {
      uninstallInlineButtons();
      document.getElementById('fullfold-content-root')?.remove();
      document.body.innerHTML =
        site === 'unsplash'
          ? `<figure data-testid="asset-grid-masonry-figure"><a href="/photos/a-9P5xjNzkoGU"><img src="https://images.unsplash.com/photo-a?w=800"></a></figure>`
          : `<div class="feeds-container"><section class="note-item"><a href="/explore/64f1a2b3c4d5e6f708091a2b"><img src="https://sns-webpic-qc.xhscdn.com/a.jpg"></a></section></div>`;
      await installInlineButtons({ listenStorage: false, url });
      expect(hosts()).toHaveLength(1);
    };
    // 持久化的分站设置：X 关闭但 Unsplash 仍开启。
    stored[INLINE_SITE_ENABLED_KEYS.x] = false;
    handleInlineStorageChange(
      { [INLINE_SITE_ENABLED_KEYS.x]: { oldValue: true, newValue: false } },
      'local',
    );
    await start('unsplash', 'https://unsplash.com/s/photos/mountain');
    // 悬停/操作区按钮由新页面安装读取持久化设置后注入。
    expect(document.querySelector('[data-fullfold-inline-host]')?.getAttribute('data-fullfold-inline')).toBe(
      'unsplash',
    );
    handleInlineStorageChange(
      { [INLINE_SITE_ENABLED_KEYS.unsplash]: { oldValue: true, newValue: false } },
      'local',
    );
    expect(hosts()).toHaveLength(0);
    // 新页面安装同样读取持久化设置：x/unsplash 关闭，xiaohongshu 仍默认开启。
    stored[INLINE_SITE_ENABLED_KEYS.unsplash] = false;
    await start('xiaohongshu', 'https://www.xiaohongshu.com/explore');
    expect(hosts()).toHaveLength(1);
    expect(document.querySelector('[data-fullfold-inline-host]')?.getAttribute('data-fullfold-inline')).toBe(
      'xiaohongshu',
    );
  });

  it('popup 设置抽屉包含总开关与十一站分站开关', () => {
    const root = existsSync(resolve(process.cwd(), 'public/_locales'))
      ? process.cwd()
      : resolve(process.cwd(), 'extension');
    const html = readFileSync(resolve(root, 'popup.html'), 'utf8');
    const drawer = html.slice(html.indexOf('id="settings-drawer"'));
    for (const id of [
      'inline-save-toggle',
      'inline-save-x-toggle',
      'inline-save-unsplash-toggle',
      'inline-save-xiaohongshu-toggle',
      'inline-save-github-toggle',
      'inline-save-pinterest-toggle',
      'inline-save-bilibili-toggle',
      'inline-save-wechat-toggle',
      'inline-save-zhihu-toggle',
      'inline-save-jike-toggle',
      'inline-save-telegram-toggle',
      'inline-save-substack-toggle',
    ]) {
      const match = drawer.match(new RegExp(`<button[^>]*id="${id}"[^>]*>`));
      expect(match, `缺少 ${id}`).not.toBeNull();
      expect(match![0]).toContain('role="switch"');
      expect(match![0]).toContain('aria-checked="true"');
    }
    expect(drawer).toContain('页内一键按钮');
    expect(drawer).toContain('X 推文');
    expect(drawer).toContain('Unsplash 照片');
    expect(drawer).toContain('小红书笔记');
    expect(drawer).toContain('GitHub 仓库与 Issue');
    expect(drawer).toContain('Pinterest 单图');
    expect(drawer).toContain('哔哩哔哩视频');
    expect(drawer).toContain('微信公众号文章');
    expect(drawer).toContain('知乎专栏与回答');
    expect(drawer).toContain('即刻帖子与长文');
    expect(drawer).toContain('Telegram 公开消息');
    expect(drawer).toContain('Substack 文章');
    const manifest = JSON.parse(readFileSync(resolve(root, 'public/manifest.json'), 'utf8')) as {
      permissions: string[];
    };
    expect(manifest.permissions).toEqual([
      'contextMenus',
      'activeTab',
      'scripting',
      'storage',
      'cookies',
      'declarativeNetRequest',
      'alarms',
      'notifications',
      'clipboardWrite',
    ]);
  });
});

describe('X 新版 focal / 回复：计数 aria-label 书签与多语言稳健注入', () => {
  function snowflake(statusIdTimeIso: string): string {
    const ms = BigInt(Date.parse(statusIdTimeIso)) - 1288834974657n;
    return ((ms << 22n) + 12345n).toString();
  }

  function newLayoutTweet(options: {
    id: string;
    label: string;
    timeText: string;
    text: string;
    icon?: string;
    quoteBookmark?: boolean;
  }): string {
    const icon = options.icon ?? '';
    return `
      <div role="article" data-navigation-stop id="tweet-${options.id}"
        aria-labelledby="id-${options.id}-author id-${options.id}-time id-${options.id}-text">
        <article role="none">
          <div id="id-${options.id}-author">
            <a href="/alice"><span>Alice</span></a><a href="/alice"><span>@alice</span></a>
          </div>
          <a id="id-${options.id}-time" href="/alice/status/${options.id}">${options.timeText}</a>
          <div id="id-${options.id}-text"><span class="max-w-full text-[length:inherit]">${options.text}</span></div>
        </article>
        ${
          options.quoteBookmark
            ? `<div data-testid="quoteTweet" id="quote-${options.id}">
                <div data-testid="tweetText">引用推文正文</div>
                <button aria-label="Bookmark">引用书签</button>
              </div>`
            : ''
        }
        <div role="group" class="actions">
          <div class="slot"><button aria-label="回复">回复</button></div>
          <div class="slot"><button aria-label="喜欢">喜欢</button></div>
          <div class="slot"><button aria-label="${options.label}">${icon}</button></div>
          <div class="slot"><button aria-label="分享">分享</button></div>
        </div>
      </div>`;
  }

  it('主推文 104/0 次书签、英文与图标兜底各自注入到对应行动栏书签前，不误注入引用/侧栏/无关按钮', async () => {
    const mainId = snowflake('2026-12-11T09:34:05.000Z');
    document.body.innerHTML = `
      <main>
        <div class="max-w-[var(--x-timeline-max-width,600px)]" id="timeline">
          ${newLayoutTweet({
            id: mainId,
            label: '104 次加入书签。加入书签',
            timeText: '17:34 · 2026年12月11日',
            text: '焦点主推文正文',
            quoteBookmark: true,
          })}
          ${newLayoutTweet({
            id: 'reply-zero',
            label: '0 次加入书签。加入书签',
            timeText: '12月11日',
            text: '回复零书签正文',
          })}
          ${newLayoutTweet({
            id: 'reply-en',
            label: '104 Bookmarks. Bookmark',
            timeText: 'Dec 11',
            text: '英文回复正文',
          })}
          ${newLayoutTweet({
            id: 'reply-ja',
            label: '104 件のブックマーク。ブックマーク',
            timeText: '12月11日',
            text: '日文回复正文',
          })}
          ${newLayoutTweet({
            id: 'reply-icon',
            label: '保存',
            timeText: '12月11日',
            text: '仅书签图标兜底',
            icon: '<svg viewBox="0 0 24 24"><use href="#icon-bookmark"></use></svg>',
          })}
        </div>
        <aside aria-label="推荐">
          ${newLayoutTweet({
            id: 'sidebar-1',
            label: '104 次加入书签。加入书签',
            timeText: '12月11日',
            text: '侧栏推荐不应注入',
          })}
        </aside>
        <div class="unrelated-card"><button aria-label="104 次加入书签。加入书签">无关卡片按钮</button></div>
      </main>`;

    await installInlineButtons({
      listenStorage: false,
      url: `https://x.com/alice/status/${mainId}`,
    });

    const articles = Array.from(document.querySelectorAll<HTMLElement>('#timeline > [role="article"]'));
    expect(articles).toHaveLength(5);
    expect(hosts()).toHaveLength(5);
    for (const article of articles) {
      expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
      const group = article.querySelector('.actions')!;
      const host = article.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
      const slots = Array.from(group.children);
      const bookmarkSlot = Array.from(group.querySelectorAll<HTMLButtonElement>('button')).find(
        (button) => button.getAttribute('aria-label') !== '回复' &&
          button.getAttribute('aria-label') !== '喜欢' &&
          button.getAttribute('aria-label') !== '分享',
      )!.parentElement!;
      expect(group.contains(host)).toBe(true);
      expect(slots.indexOf(host)).toBe(slots.indexOf(bookmarkSlot) - 1);
      expect(host.nextElementSibling).toBe(bookmarkSlot);
    }
    // 引用推内的书签、侧栏推文与无关卡片按钮都不注入，且主帖仅 1 个按钮。
    const main = document.getElementById(`tweet-${mainId}`)!;
    expect(main.querySelector('[data-testid="quoteTweet"] [data-fullfold-inline-host]')).toBeNull();
    expect(main.querySelector('[data-testid="quoteTweet"]')!.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(0);
    expect(document.querySelector('aside [data-fullfold-inline-host]')).toBeNull();
    expect(document.querySelector('.unrelated-card [data-fullfold-inline-host]')).toBeNull();

    scanInlineButtons();
    expect(hosts()).toHaveLength(5);
    for (const article of articles) {
      expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    }

    // 点击主推文按钮只标记主推文节点并进入已保存态。
    let marker: Element | null = null;
    sendReply = () => {
      marker = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    const mainHost = main.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
    buttonOf(mainHost).click();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    await vi.waitFor(() => expect(mainHost.getAttribute('data-ff-state')).toBe('saved'));
    expect(marker).toBe(main);
    expect(document.querySelectorAll('[data-fullfold-inline-target]')).toHaveLength(0);
    expect(shadowToastText()).toContain('已保存到 Fullfold');
  });
});

describe('正式版与 Dev 共享同一页面', () => {
  async function loadDev() {
    vi.resetModules();
    Object.assign(chrome.runtime, { getManifest: () => ({ version_name: '0.2.14-dev+test' }) });
    return import('../src/content/inlineButtons');
  }

  it.each(['x', 'unsplash'])('%s 双版交替扫描 30 次不移动或替换按钮，Dev 独立点击', async (site) => {
    const dev = await loadDev();
    const url = site === 'x' ? 'https://x.com/home' : 'https://unsplash.com/photos/first-AAAAAA';
    if (site === 'x') xHome();
    else document.body.innerHTML = `
      <main data-testid="photos-route">
        <header><div class="actions"><button>收藏</button><button>编辑图像</button><button class="dl">下载</button></div></header>
        <img src="https://images.unsplash.com/photo-a-AAAAAA?w=2000">
      </main>`;
    try {
      await installInlineButtons({ url, listenStorage: false });
      await dev.installInlineButtons({ url, listenStorage: false });
      const release = hosts()[0]!;
      const candidate = document.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      expect(candidate.nextElementSibling).toBe(release);
      expect(release.nextElementSibling?.matches(site === 'x' ? '.slot' : '.dl')).toBe(true);
      expect(buttonOf(candidate).title).toContain('Fullfold Dev');
      expect(buttonOf(release).title).not.toContain('Fullfold Dev');
      const observer = new MutationObserver(() => {});
      observer.observe(document.body, { subtree: true, childList: true });
      for (let i = 0; i < 30; i++) {
        scanInlineButtons();
        dev.scanInlineButtons();
      }
      expect(observer.takeRecords()).toHaveLength(0);
      observer.disconnect();
      let target: Element | null = null;
      sendReply = (msg) => {
        target = document.querySelector(`[data-fullfold-inline-target="${msg.token}"]`);
        return { ok: true, outcome: 'saved' };
      };
      buttonOf(candidate).click();
      await vi.waitFor(() => expect(candidate.dataset.ffState).toBe('saved'));
      expect(target).toBe(document.querySelector(site === 'x' ? '#tweet-100' : 'main'));
      expect(sent).toHaveLength(1);
      expect(release.dataset.ffState).toBe('idle');
      candidate.remove();
      await vi.waitFor(() => expect(release.previousElementSibling?.matches('[data-fullfold-inline-dev-host]')).toBe(true));
      expect(hosts()[0]).toBe(release);
      dev.uninstallInlineButtons();
      expect(release.isConnected).toBe(true);
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it.each([true, false])('小红书卡片双版角标错开，先安装的一版退出后另一版仍可用，Dev 先装 %s', async (devFirst) => {
    const dev = await loadDev();
    const options = { url: 'https://www.xiaohongshu.com/explore', listenStorage: false };
    document.body.innerHTML = `<section class="note-item" style="position:static">
      <a href="/explore/aaaaaaaaaaaaaaaaaaaaaaaa"><img src="https://example.com/a.jpg"></a></section>`;
    const card = document.querySelector('section')!;
    try {
      if (devFirst) await dev.installInlineButtons(options);
      await installInlineButtons(options);
      if (!devFirst) await dev.installInlineButtons(options);
      const candidate = card.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      const release = hosts()[0]!;
      expect(candidate.style.left).not.toBe(release.style.left);
      for (let i = 0; i < 30; i++) {
        dev.scanInlineButtons();
        scanInlineButtons();
      }
      expect(candidate.isConnected && release.isConnected).toBe(true);
      expect(card.querySelectorAll('[data-fullfold-inline-dev-host]')).toHaveLength(1);
      expect(hosts()).toHaveLength(1);
      if (devFirst) dev.uninstallInlineButtons();
      else uninstallInlineButtons();
      await vi.waitFor(() => expect(card.style.position).toBe('relative'));
      expect((devFirst ? release : candidate).isConnected).toBe(true);
      dev.uninstallInlineButtons();
      uninstallInlineButtons();
      expect(card.style.position).toBe('static');
    } finally {
      dev.uninstallInlineButtons();
    }
  });
});

describe('X 回复动作栏有额外操作时的折行与双版共存', () => {
  async function loadDev() {
    vi.resetModules();
    Object.assign(chrome.runtime, { getManifest: () => ({ version_name: '0.2.14-dev+test' }) });
    return import('../src/content/inlineButtons');
  }

  // 模拟 X 的容器查询隐藏规则：宽栏无 display 声明，窄栏由单类选择器 display:none 隐藏书签槽。
  const REPLY_STYLES = '<style>.x-hide-narrow-on { display: none; }</style>';

  function replyBar(options: {
    explain?: boolean;
    label?: string;
  }): string {
    const explain = options.explain === false
      ? ''
      : '<button aria-label="Explain this post" data-testid="explain">Explain</button>';
    return `<div class="@container">
      <div class="flex reply-row" style="display:flex;align-items:center;justify-content:space-between;height:20px">
        <div class="min-w-0 flex-1" data-engagement-action="reply" style="flex:1 1 0">
          <button aria-label="0 Replies. Reply">回复</button>
        </div>
        <div class="min-w-0 flex-1" data-engagement-action="retweet" style="flex:1 1 0">
          <button aria-label="0 reposts. Repost">转发</button>
        </div>
        <div class="min-w-0 flex-1" data-engagement-action="like" style="flex:1 1 0">
          <button aria-label="0 Likes. Like">喜欢</button>
        </div>
        <div class="flex shrink-0 items-center" data-x-tools style="display:flex;align-items:center">
          ${explain}
          <div class="@max-[290px]:hidden x-hide-narrow" data-bookmark-wrap>
            <span class="contents" data-bookmark-contents style="display:contents">
              <button aria-label="${options.label ?? 'Bookmark'}" data-testid="bookmark" data-engagement-action="bookmark">书签</button>
            </span>
          </div>
          <button aria-label="Share" data-testid="share" data-engagement-action="share">分享</button>
        </div>
      </div>
    </div>`;
  }

  function replyArticle(
    id: string,
    options: { explain?: boolean; label?: string } = {},
  ): string {
    return `<div role="article" data-navigation-stop id="tweet-${id}">
      <article role="none">
        <div><a href="/alice"><span>Alice</span></a></div>
        <a href="/alice/status/${id}"><time datetime="2026-12-06T09:00:00Z">12月6日</time></a>
        <div data-testid="tweetText">回复正文 ${id}</div>
      </article>
      <div class="action-host">${replyBar(options)}</div>
    </div>`;
  }

  function renderReplies(inner: string): void {
    document.head.innerHTML = REPLY_STYLES;
    document.body.innerHTML = `<main data-testid="primaryColumn">${inner}</main>`;
  }

  const replyVariants = [
    { name: '额外操作 + 无计数书签', explain: true, label: 'Bookmark', narrow: false },
    { name: '无额外操作 + 英文计数书签', explain: false, label: '104 Bookmarks. Bookmark', narrow: false },
    { name: '额外操作 + 中文计数 + 窄栏隐藏书签槽', explain: true, label: '104 次加入书签。加入书签', narrow: true },
  ] as const;

  it.each(replyVariants)('$name：单版宿主插在横排动作栏书签槽前，书签与分享仍可独立点击', async (variant) => {
    renderReplies(replyArticle('2138047571725864963', variant));
    if (variant.narrow) {
      document.querySelector('[data-bookmark-wrap]')!.classList.add('x-hide-narrow-on');
    }
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    scanInlineButtons();
    const article = document.querySelector<HTMLElement>('#tweet-2138047571725864963')!;
    const row = article.querySelector<HTMLElement>('[data-x-tools]')!;
    const wrap = article.querySelector<HTMLElement>('[data-bookmark-wrap]')!;
    const contents = article.querySelector<HTMLElement>('[data-bookmark-contents]')!;
    const bookmark = article.querySelector<HTMLButtonElement>('[data-testid="bookmark"]')!;
    const share = article.querySelector<HTMLButtonElement>('[data-testid="share"]')!;
    const host = article.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;

    expect(article.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    expect(host.parentElement).toBe(row);
    expect(host.nextElementSibling).toBe(wrap);
    expect(contents.contains(host)).toBe(false);
    expect(bookmark.parentElement).toBe(contents);
    expect(bookmark.nextElementSibling).toBeNull();
    expect(row.style.display).toBe('flex');
    // 横排 flex 子项，不靠固定坐标/绝对定位，窄宽下不会盖住书签。
    expect(host.style.display).toBe('flex');
    expect(host.style.position).toBe('static');
    expect(host.style.height).toBe('20px');
    // 单版不改书签槽样式；窄栏按原生规则隐藏书签槽，宿主仍在横排里可见。
    expect(wrap.getAttribute('style')).toBeNull();
    expect(getComputedStyle(wrap).display).toBe(variant.narrow ? 'none' : 'block');

    const nativeClicks = { bookmark: 0, share: 0 };
    bookmark.addEventListener('click', () => { nativeClicks.bookmark += 1; });
    share.addEventListener('click', () => { nativeClicks.share += 1; });
    let marker: Element | null = null;
    sendReply = () => {
      marker = document.querySelector('[data-fullfold-inline-target]');
      return { ok: true, outcome: 'saved' };
    };
    buttonOf(host).click();
    await vi.waitFor(() => expect(host.getAttribute('data-ff-state')).toBe('saved'));
    expect(sent).toHaveLength(1);
    expect(marker).toBe(article);
    expect(nativeClicks).toEqual({ bookmark: 0, share: 0 });
    // 原生书签/分享保有独立点击区，点击它们不会触发剪藏请求。
    bookmark.click();
    share.click();
    expect(nativeClicks).toEqual({ bookmark: 1, share: 1 });
    expect(sent).toHaveLength(1);
  });

  it('滚动换卡重建动作栏与媒体变化后仍只保留一个入口并重新锚定到新书签槽', async () => {
    renderReplies(
      `${replyArticle('1001', { explain: true, label: 'Bookmark' })}` +
      `${replyArticle('1002', { explain: true, label: '0 次加入书签。加入书签' })}`,
    );
    await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
    scanInlineButtons();
    const first = document.querySelector<HTMLElement>('#tweet-1001')!;
    const oldHost = first.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
    // 模拟虚拟列表复用节点：动作栏整段重渲染，同时正文区插入媒体。
    const actionHost = first.querySelector<HTMLElement>('.action-host')!;
    actionHost.innerHTML = replyBar({ explain: true, label: '12 Bookmarks. Bookmark' });
    first.classList.add('has-media');
    const extra = document.createElement('div');
    extra.innerHTML = '<img src="https://pbs.twimg.com/media/demo.jpg" alt="">';
    first.querySelector('[data-testid="tweetText"]')!.after(extra);

    scanInlineButtons();
    const newRow = first.querySelector<HTMLElement>('[data-x-tools]')!;
    const newWrap = first.querySelector<HTMLElement>('[data-bookmark-wrap]')!;
    const newHost = first.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
    expect(first.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    expect(oldHost.isConnected).toBe(false);
    expect(newHost.parentElement).toBe(newRow);
    expect(newHost.nextElementSibling).toBe(newWrap);
    expect(newWrap.querySelector('[data-testid="bookmark"]')).not.toBeNull();
    const second = document.querySelector<HTMLElement>('#tweet-1002')!;
    expect(second.querySelectorAll('[data-fullfold-inline-host]')).toHaveLength(1);
    expect(second.querySelector('[data-fullfold-inline-host]')!.nextElementSibling).toBe(
      second.querySelector('[data-bookmark-wrap]'),
    );
  });

  it('当前构建双版并存：两宿主同排相邻在书签槽前，30 次交替扫描零改动，各自独立点击', async () => {
    const dev = await loadDev();
    renderReplies(replyArticle('2001', { explain: true, label: 'Bookmark' }));
    try {
      await installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
      await dev.installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
      const article = document.querySelector<HTMLElement>('#tweet-2001')!;
      const row = article.querySelector<HTMLElement>('[data-x-tools]')!;
      const wrap = article.querySelector<HTMLElement>('[data-bookmark-wrap]')!;
      const release = hosts()[0]!;
      const candidate = article.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      expect(candidate.parentElement).toBe(row);
      expect(release.parentElement).toBe(row);
      expect(candidate.nextElementSibling).toBe(release);
      expect(release.nextElementSibling).toBe(wrap);
      expect(wrap.hasAttribute('data-fullfold-inline-dev-x-row')).toBe(false);
      expect(wrap.getAttribute('style')).toBeNull();

      const observer = new MutationObserver(() => {});
      observer.observe(document.body, { subtree: true, childList: true });
      for (let i = 0; i < 30; i++) {
        scanInlineButtons();
        dev.scanInlineButtons();
      }
      expect(observer.takeRecords()).toHaveLength(0);
      observer.disconnect();

      let marker: Element | null = null;
      sendReply = () => {
        marker = document.querySelector('[data-fullfold-inline-target]');
        return { ok: true, outcome: 'saved' };
      };
      buttonOf(candidate).click();
      await vi.waitFor(() => expect(candidate.dataset.ffState).toBe('saved'));
      expect(marker).toBe(article);
      expect(sent).toHaveLength(1);
      expect(release.dataset.ffState).toBe('idle');
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it.each([true, false])('旧正式版宿主已在书签槽内时 Dev 仅横排化该槽、不重叠不挤下书签，退出恢复原样（旧版先装 %s）', async (legacyFirst) => {
    const dev = await loadDev();
    // 先不注入原站样式，让 Dev 按真实加载顺序先创建自己的规则，再模拟页面规则在后。
    document.head.innerHTML = '';
    document.body.innerHTML = `<main data-testid="primaryColumn">${
      replyArticle('3001', { explain: true, label: 'Bookmark' })
    }</main>`;
    const article = document.querySelector<HTMLElement>('#tweet-3001')!;
    const contents = article.querySelector<HTMLElement>('[data-bookmark-contents]')!;
    const wrap = article.querySelector<HTMLElement>('[data-bookmark-wrap]')!;
    const bookmark = article.querySelector<HTMLButtonElement>('[data-testid="bookmark"]')!;
    const legacy = document.createElement('span');
    legacy.className = 'ff-inline-host';
    legacy.setAttribute('data-fullfold-inline-host', 'x');
    legacy.setAttribute('data-fullfold-inline', 'x');
    legacy.setAttribute('data-fullfold-inline-kind', 'x-tweet');
    legacy.setAttribute('data-ff-variant', 'x-action');
    legacy.style.cssText = 'display:flex;height:34px;width:34px';
    // 槽上已有的无关行内样式必须原样保留，Dev 不写入 display 等属性。
    wrap.style.setProperty('--x-probe', '1');
    const originalStyle = wrap.getAttribute('style');
    try {
      if (legacyFirst) contents.insertBefore(legacy, bookmark);
      await dev.installInlineButtons({ listenStorage: false, url: 'https://x.com/home' });
      if (!legacyFirst) contents.insertBefore(legacy, bookmark);
      await vi.waitFor(() =>
        expect(wrap.getAttribute('data-fullfold-inline-dev-x-row')).toBe('1'),
      );
      const row = article.querySelector<HTMLElement>('[data-x-tools]')!;
      const candidate = article.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      expect(candidate.parentElement).toBe(row);
      expect(candidate.nextElementSibling).toBe(wrap);
      expect(legacy.parentElement).toBe(contents);
      expect(legacy.nextElementSibling).toBe(bookmark);
      expect(wrap.style.getPropertyValue('display')).toBe('');
      expect(wrap.getAttribute('style')).toBe(originalStyle);
      expect(getComputedStyle(wrap).display).toBe('flex');
      document.head.insertAdjacentHTML('beforeend', REPLY_STYLES);
      const rowStyle = document.getElementById('fullfold-inline-dev-x-row-style');
      expect(rowStyle?.textContent).toContain('[data-fullfold-inline-dev-x-row]');
      expect(rowStyle?.textContent).toContain('display: flex');
      // 先于原站样式注入，同为单类/属性选择器时由后序的原站隐藏规则胜出。
      expect(document.head.firstElementChild).toBe(rowStyle);
      expect(getComputedStyle(wrap).display).toBe('flex');

      // 真实 Dev 模块连续重扫：属性与横排稳定，不能在 flex/block 间来回跳。
      for (let i = 0; i < 12; i++) {
        contents.insertBefore(legacy, bookmark);
        dev.scanInlineButtons();
        expect(wrap.getAttribute('data-fullfold-inline-dev-x-row')).toBe('1');
        expect(getComputedStyle(wrap).display).toBe('flex');
        expect(wrap.getAttribute('style')).toBe(originalStyle);
      }

      // 原生窄栏隐藏规则（单类、同优先级、在 Dev 规则之后）仍生效，Dev 不强制显示；
      // 离开窄栏断点后无需重扫即自动恢复横排。
      wrap.classList.add('x-hide-narrow-on');
      expect(getComputedStyle(wrap).display).toBe('none');
      dev.scanInlineButtons();
      expect(wrap.getAttribute('data-fullfold-inline-dev-x-row')).toBe('1');
      expect(getComputedStyle(wrap).display).toBe('none');
      wrap.classList.remove('x-hide-narrow-on');
      expect(getComputedStyle(wrap).display).toBe('flex');
      expect(wrap.getAttribute('style')).toBe(originalStyle);

      const nativeClicks = { bookmark: 0, share: 0 };
      bookmark.addEventListener('click', () => { nativeClicks.bookmark += 1; });
      article.querySelector<HTMLButtonElement>('[data-testid="share"]')!
        .addEventListener('click', () => { nativeClicks.share += 1; });
      buttonOf(candidate).click();
      await vi.waitFor(() => expect(candidate.getAttribute('data-ff-state')).toBe('saved'));
      expect(sent).toHaveLength(1);
      bookmark.click();
      article.querySelector<HTMLButtonElement>('[data-testid="share"]')!.click();
      expect(nativeClicks).toEqual({ bookmark: 1, share: 1 });
      expect(sent).toHaveLength(1);

      // 旧正式版退出后，Dev 重扫撤掉横排标记并恢复原槽样式，Dev 入口仍留在动作栏。
      legacy.remove();
      dev.scanInlineButtons();
      expect(wrap.hasAttribute('data-fullfold-inline-dev-x-row')).toBe(false);
      expect(getComputedStyle(wrap).display).toBe('block');
      expect(wrap.getAttribute('style')).toBe(originalStyle);
      expect(candidate.parentElement).toBe(row);

      // 再次并存后卸载 Dev：撤掉标记与注入规则，旧正式版宿主和槽原样保留。
      contents.insertBefore(legacy, bookmark);
      dev.scanInlineButtons();
      expect(wrap.getAttribute('data-fullfold-inline-dev-x-row')).toBe('1');
      dev.uninstallInlineButtons();
      expect(wrap.hasAttribute('data-fullfold-inline-dev-x-row')).toBe(false);
      expect(getComputedStyle(wrap).display).toBe('block');
      expect(wrap.getAttribute('style')).toBe(originalStyle);
      expect(document.getElementById('fullfold-inline-dev-x-row-style')).toBeNull();
      expect(legacy.isConnected).toBe(true);
      expect(contents.contains(legacy)).toBe(true);
    } finally {
      dev.uninstallInlineButtons();
    }
  });
});

describe('Pinterest 新版图片作品页内收原图', () => {
  async function loadDev() {
    vi.resetModules();
    Object.assign(chrome.runtime, { getManifest: () => ({ version_name: '0.2.14-dev+test' }) });
    return import('../src/content/inlineButtons');
  }

  it('真实 closeup 容器内双版各一个 Dev/正式入口，只指当前图片且一次 Dev 点击只保存该图', async () => {
    const dev = await loadDev();
    document.body.innerHTML = buildPinterestCloseupPage();
    try {
      await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      await dev.installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      const closeup = document.querySelector<HTMLElement>(
        `#closeup-image-container-${PINTEREST_CLOSEUP_ID}`,
      )!;
      const releaseHost = closeup.querySelector<HTMLElement>('[data-fullfold-inline-host]')!;
      const devHost = closeup.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      expect(releaseHost).not.toBeNull();
      expect(devHost).not.toBeNull();
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(2);
      expect(document.querySelectorAll('[data-testid="related-pins"] .ff-inline-host')).toHaveLength(0);
      expect(document.querySelectorAll('[data-grid-item] [data-fullfold-inline-host]')).toHaveLength(0);
      expect(document.querySelectorAll('[data-grid-item] [data-fullfold-inline-dev-host]')).toHaveLength(0);
      for (const host of [releaseHost, devHost]) {
        expect(host.parentElement).toBe(closeup);
        expect(host.getAttribute('data-fullfold-inline-kind')).toBe('pinterest-pin');
        expect(host.getAttribute('data-ff-variant')).toBe('corner');
        expect(host.getAttribute('data-ff-visible')).toBe('false');
      }
      expect(buttonOf(devHost).title).toContain('Fullfold Dev');
      closeup.dispatchEvent(new MouseEvent('mouseenter'));
      expect(devHost.getAttribute('data-ff-visible')).toBe('true');
      expect(releaseHost.getAttribute('data-ff-visible')).toBe('true');

      let marked: Element | null = null;
      sendReply = () => {
        marked = document.querySelector('[data-fullfold-inline-target]');
        return { ok: true, outcome: 'saved' };
      };
      buttonOf(devHost).click();
      await vi.waitFor(() => expect(devHost.getAttribute('data-ff-state')).toBe('saved'));
      expect(sent).toHaveLength(1);
      expect(sent[0]).toMatchObject({
        type: MSG_INLINE_CAPTURE,
        site: 'pinterest',
        kind: 'pinterest-pin',
      });
      expect(marked).toBe(closeup);
      expect(releaseHost.getAttribute('data-ff-state')).toBe('idle');

      const result = await runInlineExtraction(document, window, {
        site: 'pinterest',
        kind: 'pinterest-pin',
        selector: `#closeup-image-container-${PINTEREST_CLOSEUP_ID}`,
        pageUrl: MULTISITE2_URLS.pinterestCloseup,
        pageTitle: '合成图片作品 | Pinterest',
      });
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.article.inlineImages).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
      expect(result.article.cover).toBe(PINTEREST_CLOSEUP_ORIGINAL);
      expect(result.article.sourceUrl).toBe(MULTISITE2_URLS.pinterestCloseup);
      for (const noise of [
        PINTEREST_CLOSEUP_PREVIEW,
        PINTEREST_CLOSEUP_OG,
        PINTEREST_CLOSEUP_RELATED,
        PINTEREST_CLOSEUP_AD,
        PINTEREST_CLOSEUP_VIDEO_POSTER,
      ]) {
        expect(result.article.markdown).not.toContain(noise);
      }
      expect(result.article.markdown).not.toContain('/1200x/');
      expect(result.article.markdown).toContain(PINTEREST_CLOSEUP_ORIGINAL);
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it('新版视频作品主容器不注入任何入口，不把视频封面当图片作品', async () => {
    const dev = await loadDev();
    document.body.innerHTML = buildPinterestCloseupVideoPage();
    try {
      await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      await dev.installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(0);
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it('动作栏异步水合出 closeup 容器后由观察者补挂唯一入口，不依赖旧 testid', async () => {
    document.body.innerHTML = `
      <main>
        <div data-testid="closeup-metadata-details-flex"><h1>合成图片作品</h1></div>
      </main>`;
    await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
    expect(hosts()).toHaveLength(0);
    document.querySelector('main')!.insertAdjacentHTML(
      'afterbegin',
      `<section id="closeup-image-container-${PINTEREST_CLOSEUP_ID}">
        <img src="${PINTEREST_CLOSEUP_PREVIEW}" alt="合成主图">
      </section>`,
    );
    await vi.waitFor(() => expect(hosts()).toHaveLength(1));
    const closeup = document.querySelector(`#closeup-image-container-${PINTEREST_CLOSEUP_ID}`)!;
    expect(hosts()[0]!.parentElement).toBe(closeup);
    expect(document.querySelector('[data-fullfold-inline-kind="pinterest-pin"]')).not.toBeNull();
    scanInlineButtons();
    expect(hosts()).toHaveLength(1);
  });

  it.each(['stale-first', 'current-first'] as const)('多 closeup 容器（%s）只为当前 URL Pin 注入入口，不误挂旧作品', async (order) => {
    const dev = await loadDev();
    document.body.innerHTML = buildPinterestMultiCloseupPage({ order });
    try {
      await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      await dev.installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      const current = document.querySelector<HTMLElement>(
        `#closeup-image-container-${PINTEREST_CLOSEUP_ID}`,
      )!;
      const stale = document.querySelector<HTMLElement>(
        `#closeup-image-container-${PINTEREST_CLOSEUP_STALE_ID}`,
      )!;
      expect(current.querySelectorAll('.ff-inline-host')).toHaveLength(2);
      expect(stale.querySelectorAll('.ff-inline-host')).toHaveLength(0);
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(2);
      const devHost = current.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      let marked: Element | null = null;
      sendReply = () => {
        marked = document.querySelector('[data-fullfold-inline-target]');
        return { ok: true, outcome: 'saved' };
      };
      buttonOf(devHost).click();
      await vi.waitFor(() => expect(devHost.getAttribute('data-ff-state')).toBe('saved'));
      expect(marked).toBe(current);
      expect(sent).toHaveLength(1);
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it('URL 当前 Pin 尚无容器且只剩旧容器时不注入，也不残留上一作品入口', async () => {
    const dev = await loadDev();
    document.body.innerHTML = buildPinterestMultiCloseupPage({ includeCurrent: false });
    try {
      await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      await dev.installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(0);

      // 同一页面以旧容器归属的 URL 装载后入口只在该容器；容器随后切走且当前 URL 无匹配时清掉旧入口。
      uninstallInlineButtons();
      dev.uninstallInlineButtons();
      const staleUrl = `https://uk.pinterest.com/pin/${PINTEREST_CLOSEUP_STALE_ID}/`;
      await dev.installInlineButtons({ listenStorage: false, url: staleUrl });
      const stale = document.querySelector<HTMLElement>(
        `#closeup-image-container-${PINTEREST_CLOSEUP_STALE_ID}`,
      )!;
      expect(stale.querySelectorAll('.ff-inline-host')).toHaveLength(1);
      stale.id = `closeup-image-container-${PINTEREST_CLOSEUP_ID}`;
      dev.scanInlineButtons();
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(0);
    } finally {
      dev.uninstallInlineButtons();
    }
  });

  it('旧 data-testid=closeup-content 静态主图：相关推荐视频不阻断入口，Dev 一次点击只存主图原图', async () => {
    const dev = await loadDev();
    document.body.innerHTML = buildPinterestLegacyCloseupContentPage();
    try {
      await installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      await dev.installInlineButtons({ listenStorage: false, url: MULTISITE2_URLS.pinterestCloseup });
      const closeup = document.querySelector<HTMLElement>('[data-testid="closeup-content"]')!;
      expect(closeup.querySelectorAll('.ff-inline-host')).toHaveLength(2);
      expect(document.querySelectorAll('.ff-inline-host')).toHaveLength(2);
      expect(document.querySelectorAll('[data-testid="related-pins"] .ff-inline-host')).toHaveLength(0);
      closeup.dispatchEvent(new MouseEvent('mouseenter'));
      const devHost = closeup.querySelector<HTMLElement>('[data-fullfold-inline-dev-host]')!;
      expect(devHost.getAttribute('data-ff-visible')).toBe('true');
      let marked: Element | null = null;
      sendReply = () => {
        marked = document.querySelector('[data-fullfold-inline-target]');
        return { ok: true, outcome: 'saved' };
      };
      buttonOf(devHost).click();
      await vi.waitFor(() => expect(devHost.getAttribute('data-ff-state')).toBe('saved'));
      expect(marked).toBe(closeup);
      expect(sent).toHaveLength(1);
      expect(sent[0]).toMatchObject({ site: 'pinterest', kind: 'pinterest-pin' });

      const result = await runInlineExtraction(document, window, {
        site: 'pinterest',
        kind: 'pinterest-pin',
        selector: '[data-testid="closeup-content"]',
        pageUrl: MULTISITE2_URLS.pinterestCloseup,
        pageTitle: '旧结构静态图片作品 | Pinterest',
      });
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.article.inlineImages).toEqual([PINTEREST_CLOSEUP_ORIGINAL]);
      expect(result.article.cover).toBe(PINTEREST_CLOSEUP_ORIGINAL);
      expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_VIDEO_POSTER);
      expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_STALE_PREVIEW);
      expect(result.article.markdown).not.toContain(PINTEREST_CLOSEUP_STALE_ORIGINAL);
    } finally {
      dev.uninstallInlineButtons();
    }
  });
});
