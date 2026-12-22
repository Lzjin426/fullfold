// @vitest-environment jsdom
// @vitest-environment-options { "url": "https://x.com/alice/status/111" }
/**
 * 第97项：网页视频拖入现有接收区回归。
 * 只提交被拖动的单一视频；封面不走存图；取消不提交；多视频无法唯一确认时明确提示不提交。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_PAGE_VIDEO,
} from '../src/lib/contentMessages';
import { hotDropTargetRect, layoutDropTarget } from '../src/lib/dragState';
import { extractVideoDrag } from '../src/content/videoDrag';

const sent: Array<Record<string, unknown>> = [];
let reply: Record<string, unknown> = { ok: true, outcome: 'saved' };
let sendGate: Promise<void> | null = null;
let uninstall: (() => void) | null = null;

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        if (sendGate) await sendGate;
        return reply;
      },
      onMessage: { addListener: () => undefined, removeListener: () => undefined },
    },
    storage: {
      local: { get: async () => ({}), set: async () => undefined },
      onChanged: { addListener: () => undefined, removeListener: () => undefined },
    },
  });
}

function shadow(): ShadowRoot {
  const host = document.getElementById('fullfold-content-root');
  if (!host?.shadowRoot) throw new Error('shadow root missing');
  return host.shadowRoot;
}

function dragEvent(type: string, x = 0, y = 0, extra: Record<string, unknown> = {}): Event {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, 'clientX', { value: x });
  Object.defineProperty(event, 'clientY', { value: y });
  for (const [key, value] of Object.entries(extra)) Object.defineProperty(event, key, { value });
  return event;
}

function pointerDown(target: Element, x: number, y: number): void {
  target.dispatchEvent(
    new MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: x, clientY: y }),
  );
}

beforeEach(() => {
  sent.length = 0;
  reply = { ok: true, outcome: 'saved' };
  sendGate = null;
  installChrome();
  document.body.innerHTML = '';
  document.head.innerHTML = '<title>视频页面标题</title>';
});

afterEach(async () => {
  uninstall?.();
  uninstall = null;
  vi.unstubAllGlobals();
});

describe('extractVideoDrag', () => {
  it('只认视频与已识别播放器：普通文章图片返回 null', () => {
    document.body.innerHTML = '<article><img id="pic" src="https://example.com/a.jpg"></article>';
    expect(extractVideoDrag(document.getElementById('pic'))).toBeNull();
  });

  it('拖播放器封面归到同一播放器视频，封面只取播放器自身', () => {
    document.body.innerHTML = `
      <meta property="og:image" content="https://example.com/wrong-og.jpg">
      <div class="video-player">
        <video src="https://cdn.example.com/v.mp4" poster="https://cdn.example.com/p.jpg"></video>
        <img id="cover" src="https://cdn.example.com/p.jpg">
      </div>`;
    const info = extractVideoDrag(document.getElementById('cover'));
    expect(info).not.toBeNull();
    expect(info!.unique).toBe(true);
    expect(info!.mediaUrl).toBe('https://cdn.example.com/v.mp4');
    expect(info!.poster).toBe('https://cdn.example.com/p.jpg');
    expect(info!.poster).not.toContain('wrong-og');
  });
});

describe('视频拖入接收区', () => {
  it('单视频页面：按下临时可拖、起拖显示「松开下载视频」、区内松手只发一条视频提交', async () => {
    document.body.innerHTML = `
      <video id="v" src="https://cdn.example.com/v.mp4" poster="https://cdn.example.com/p.jpg"></video>`;
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const video = document.getElementById('v') as HTMLVideoElement;

    pointerDown(video, 200, 300);
    expect(video.getAttribute('draggable')).toBe('true');
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('松开下载视频');

    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const overX = layout.left + 20;
    const overY = layout.top + 20;
    // 变蓝时命中范围按放大后的矩形；取放大后仍在内侧的点。
    const hotRect = hotDropTargetRect(layout);
    const hotX = hotRect.left + 20;
    const hotY = hotRect.top + 20;
    const over = dragEvent('dragover', hotX, hotY);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(true);
    expect(dock.classList.contains('hot')).toBe(true);
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('松开下载视频');

    const drop = dragEvent('drop', hotX, hotY);
    document.dispatchEvent(drop);
    expect(drop.defaultPrevented).toBe(true);
    await vi.waitFor(() =>
      expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(1),
    );
    expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(false);
    const message = sent.find((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)!;
    expect(message.pageUrl).toBe(location.href);
    expect(message.mediaUrl).toBe('https://cdn.example.com/v.mp4');
    expect(message.poster).toBe('https://cdn.example.com/p.jpg');
    expect(message.title).toBe('视频页面标题');
    await vi.waitFor(() =>
      expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('已提交下载'),
    );
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    expect(video.hasAttribute('draggable')).toBe(false);
    void overX;
    void overY;
  });

  it('视频保存中准确显示「正在提交视频…」而非「正在保存原图…」，松手 dragend 后不丢类型', async () => {
    let release!: () => void;
    sendGate = new Promise<void>((resolve) => {
      release = resolve;
    });
    document.body.innerHTML =
      '<video id="v" src="https://cdn.example.com/v.mp4" poster="https://cdn.example.com/p.jpg"></video>';
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const video = document.getElementById('v')!;
    pointerDown(video, 200, 300);
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const hotRect = hotDropTargetRect(layout);
    document.dispatchEvent(dragEvent('drop', hotRect.left + 10, hotRect.top + 10));
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    await vi.waitFor(() =>
      expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(1),
    );
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.classList.contains('saving')).toBe(true);
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('正在提交视频…');
    expect(dock.textContent).not.toContain('正在保存原图');
    release();
    sendGate = null;
    await vi.waitFor(() =>
      expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('已提交下载'),
    );
  });

  it('拖播放器封面只提交视频，不误存封面原图', async () => {
    document.body.innerHTML = `
      <div data-testid="videoPlayer">
        <video src="https://cdn.example.com/one.mp4" poster="https://cdn.example.com/one.jpg"></video>
        <img id="cover" src="https://cdn.example.com/one.jpg">
      </div>`;
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const cover = document.getElementById('cover')!;
    pointerDown(cover, 200, 300);
    cover.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const hotRect = hotDropTargetRect(layout);
    document.dispatchEvent(dragEvent('drop', hotRect.left + 10, hotRect.top + 10));
    await vi.waitFor(() =>
      expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(1),
    );
    expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(false);
    expect(sent[0]!.mediaUrl).toBe('https://cdn.example.com/one.mp4');
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
  });

  it('区外松手、Esc 与 dragend 取消均不提交视频', async () => {
    document.body.innerHTML =
      '<video id="v" src="https://cdn.example.com/v.mp4"></video>';
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const video = document.getElementById('v')!;
    pointerDown(video, 200, 300);
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    document.dispatchEvent(dragEvent('drop', layout.left - 30, layout.top - 30));
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(0);
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    pointerDown(video, 200, 300);
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(0);
    expect(document.getElementById('fullfold-content-root')).toBeNull();
  });

  it('多视频同页且无单条来源：明确提示，区内松手也不提交、不存图', async () => {
    document.body.innerHTML = `
      <div class="list">
        <div class="card"><video id="a" src="https://cdn.example.com/a.mp4"></video></div>
        <div class="card"><video id="b" src="https://cdn.example.com/b.mp4"></video></div>
      </div>`;
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const video = document.getElementById('a')!;
    pointerDown(video, 200, 300);
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toContain('无法唯一确认');
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const hotRect = hotDropTargetRect(layout);
    document.dispatchEvent(dragEvent('drop', hotRect.left + 10, hotRect.top + 10));
    expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toBe(false);
    expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(false);
    await vi.waitFor(() =>
      expect(shadow().querySelector<HTMLElement>('.ff-dock')?.textContent ?? '').toContain('无法唯一确认'),
    );
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
  });

  it('多视频卡片各有单条详情来源时，只提交被拖动的那个来源', async () => {
    document.body.innerHTML = `
      <article data-testid="tweet">
        <a href="https://x.com/alice/status/111">帖子一</a>
        <video id="a" src="https://cdn.example.com/a.mp4"></video>
      </article>
      <article data-testid="tweet">
        <a href="https://x.com/bob/status/222">帖子二</a>
        <video id="b" src="https://cdn.example.com/b.mp4"></video>
      </article>`;
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    const video = document.getElementById('b')!;
    pointerDown(video, 200, 300);
    video.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const hotRect = hotDropTargetRect(layout);
    document.dispatchEvent(dragEvent('drop', hotRect.left + 10, hotRect.top + 10));
    await vi.waitFor(() =>
      expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)).toHaveLength(1),
    );
    const message = sent.find((msg) => msg.type === MSG_SAVE_PAGE_VIDEO)!;
    expect(message.pageUrl).toBe('https://x.com/bob/status/222');
    expect(message.mediaUrl).toBe('https://cdn.example.com/b.mp4');
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
  });

  it('原生控制条区域按下不开启视频可拖，避免劫持进度条/全屏', async () => {
    document.body.innerHTML =
      '<video id="v" controls src="https://cdn.example.com/v.mp4"></video>';
    const video = document.getElementById('v') as HTMLVideoElement;
    vi.spyOn(video, 'getBoundingClientRect').mockReturnValue({
      left: 100,
      top: 100,
      right: 500,
      bottom: 380,
      width: 400,
      height: 280,
      x: 100,
      y: 100,
      toJSON: () => ({}),
    } as DOMRect);
    const mod = await import('../src/content/dragSave');
    uninstall = mod.uninstallDragSave;
    mod.installDragSave();
    pointerDown(video, 200, 360);
    expect(video.hasAttribute('draggable')).toBe(false);
    window.dispatchEvent(new Event('pointerup'));
    pointerDown(video, 200, 180);
    expect(video.getAttribute('draggable')).toBe('true');
    window.dispatchEvent(new Event('pointerup'));
    expect(video.hasAttribute('draggable')).toBe(false);
  });
});

describe('extractVideoDrag 新版 X role=link 引用容器', () => {
  it('多视频页主帖视频归主帖 URL，引用推内视频归引用自己的 URL', () => {
    document.body.innerHTML = `
      <div role="article" aria-labelledby="id__m-author id__m-time id__m-text">
        <article role="none">
          <div id="id__m-author">
            <img src="https://pbs.twimg.com/profile_images/1/alice.jpg" alt="">
            <span>Alice</span><span>@alice</span>
          </div>
          <a id="id__m-time" href="/alice/status/111">1:47 PM · Dec 20, 2026</a>
          <div><span class="max-w-full text-[length:inherit]">主帖带视频</span></div>
          <div>
            <video id="main-video" src="https://cdn.example.com/main.mp4" poster="https://cdn.example.com/main.jpg"></video>
          </div>
          <div role="link">
            <div>
              <img src="https://pbs.twimg.com/profile_images/2/bob.jpg" alt="">
              <span>Bob</span><span>@bob</span>
            </div>
            <a href="/bob/status/222">8:00 AM · Dec 19, 2026</a>
            <div><span class="max-w-full text-[length:inherit]">引用带视频</span></div>
            <video id="quote-video" src="https://cdn.example.com/quote.mp4" poster="https://cdn.example.com/quote.jpg"></video>
          </div>
        </article>
      </div>`;

    const main = extractVideoDrag(document.getElementById('main-video'));
    expect(main).not.toBeNull();
    expect(main!.unique).toBe(true);
    expect(main!.mediaUrl).toBe('https://cdn.example.com/main.mp4');
    expect(main!.pageUrl).toContain('/alice/status/111');
    expect(main!.pageUrl).not.toContain('/bob/status/222');

    const quote = extractVideoDrag(document.getElementById('quote-video'));
    expect(quote).not.toBeNull();
    expect(quote!.unique).toBe(true);
    expect(quote!.mediaUrl).toBe('https://cdn.example.com/quote.mp4');
    expect(quote!.pageUrl).toContain('/bob/status/222');
    expect(quote!.pageUrl).not.toContain('/alice/status/111');
  });
});
