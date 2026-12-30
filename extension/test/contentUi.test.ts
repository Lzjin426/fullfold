// @vitest-environment jsdom
/**
 * content script 页面内浮层回归：挑图画廊默认不勾选、支持筛选/全选/反选并只保存勾选项；
 * 拖拽胶囊只在图片拖拽时出现、取消后零残留；Alt+右键拦截菜单并请求保存原图。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CollectedPageImage } from '../src/lib/collect';
import {
  MSG_CAPTURE_VISIBLE,
  MSG_GALLERY_SAVE,
  MSG_SAVE_PAGE_IMAGE,
  MSG_SAVE_SCREENSHOT,
} from '../src/lib/contentMessages';
import { hotDropTargetRect, layoutDropTarget } from '../src/lib/dragState';
import { BRAND_ICON_DATA_URL, BRAND_ICON_FALLBACK_DATA_URL } from '../src/content/brandIcon';

const sent: Array<Record<string, unknown>> = [];
let uninstallDragSave: (() => void) | null = null;

type SaveReply =
  | Record<string, unknown>
  | ((message: Record<string, unknown>) => Record<string, unknown> | Promise<Record<string, unknown>>);
let saveReply: SaveReply = { ok: true, outcome: 'saved' };
let captureReply: Record<string, unknown> = {
  ok: true,
  dataUrl: 'data:image/png;base64,AAAA',
};
let duringCapture: (() => void) | null = null;
let sendFailure: Error | null = null;
let sendGate: Promise<void> | null = null;

const originalVisualViewport = Object.getOwnPropertyDescriptor(window, 'visualViewport');
const originalClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');

function setVisualViewport(value: unknown): void {
  Object.defineProperty(window, 'visualViewport', { configurable: true, value });
}

function setWindowMetric(
  name: 'innerWidth' | 'innerHeight' | 'devicePixelRatio' | 'scrollX' | 'scrollY',
  value: number,
): void {
  Object.defineProperty(window, name, { configurable: true, value });
}

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        if (message.type === MSG_CAPTURE_VISIBLE) {
          const hook = duringCapture;
          duringCapture = null;
          hook?.();
          return captureReply;
        }
        if (sendGate) await sendGate;
        if (sendFailure) throw sendFailure;
        return typeof saveReply === 'function' ? await saveReply(message) : saveReply;
      },
      onMessage: { addListener: () => undefined, removeListener: () => undefined },
    },
    storage: {
      local: { get: async () => ({}), set: async () => undefined },
      onChanged: { addListener: () => undefined, removeListener: () => undefined },
    },
  });
}

function images(): CollectedPageImage[] {
  return [
    { url: 'https://example.com/a.jpg', alt: 'A', caption: '', width: 1600, height: 1200 },
    { url: 'https://example.com/b.jpg', alt: 'B', caption: '', width: 800, height: 600 },
    { url: 'https://example.com/icon.png', alt: 'icon', caption: '', width: 32, height: 32 },
    { url: 'https://example.com/c.jpg', alt: 'C', caption: '', width: 500, height: 500 },
  ];
}

function shadow(): ShadowRoot {
  const host = document.getElementById('fullfold-content-root');
  if (!host?.shadowRoot) throw new Error('shadow root missing');
  return host.shadowRoot;
}

function rafPolyfill(): void {
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(Date.now()), 0);
    return 1;
  });
}

function resetMetrics(): void {
  setWindowMetric('innerWidth', 1024);
  setWindowMetric('innerHeight', 768);
  setWindowMetric('devicePixelRatio', 1);
  setWindowMetric('scrollX', 0);
  setWindowMetric('scrollY', 0);
}

beforeEach(() => {
  sent.length = 0;
  saveReply = { ok: true, outcome: 'saved' };
  captureReply = { ok: true, dataUrl: 'data:image/png;base64,AAAA' };
  duringCapture = null;
  sendFailure = null;
  sendGate = null;
  resetMetrics();
  document.body.innerHTML = '';
  installChrome();
  rafPolyfill();
});

afterEach(() => {
  uninstallDragSave?.();
  uninstallDragSave = null;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.body.innerHTML = '';
  document.getElementById('fullfold-content-root')?.remove();
  resetMetrics();
  if (originalVisualViewport) Object.defineProperty(window, 'visualViewport', originalVisualViewport);
  else delete (window as unknown as Record<string, unknown>).visualViewport;
  if (originalClipboard) Object.defineProperty(navigator, 'clipboard', originalClipboard);
  else delete (navigator as unknown as Record<string, unknown>).clipboard;
});

describe('挑图画廊（页面内浮层）', () => {
  it('默认「仅高清图」过滤小图标且默认不勾选任何图片；全选/反选/逐张勾选后只保存勾选项', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
      excerpt: '作品详情摘要',
    });
    const root = shadow();
    const items = () => Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-pk-item'));
    const saveBtn = () => root.querySelector<HTMLButtonElement>('[data-role="save"]')!;

    // 仅高清图：32px 图标被过滤，剩 3 张；默认没有一张被勾选，不存在“一键保存所有图片”。
    expect(items()).toHaveLength(3);
    expect(root.querySelectorAll('.ff-pk-item.selected')).toHaveLength(0);
    expect(saveBtn().disabled).toBe(true);
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 0 张原图');

    // 切到全部图片：小图标仍被 junk 规则过滤（<48px 或 1×1）。
    const allBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-seg button')).find(
      (btn) => btn.textContent === '全部图片',
    )!;
    allBtn.click();
    expect(items()).toHaveLength(3);

    // 逐张多选
    items()[0]!.click();
    items()[1]!.click();
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 2 张原图');
    expect(saveBtn().textContent).toBe('保存选中的 2 张原图');

    // 反选：可见项里未选的变成选中、选中的取消。
    root.querySelector<HTMLButtonElement>('[data-role="invert"]')!.click();
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 1 张原图');

    // 全选 → 保存发送全部可见项
    root.querySelector<HTMLButtonElement>('[data-role="select-all"]')!.click();
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 3 张原图');
    saveBtn().click();
    await vi.waitFor(() => expect(sent.some((msg) => msg.type === MSG_GALLERY_SAVE)).toBe(true));
    const message = sent.find((msg) => msg.type === MSG_GALLERY_SAVE)!;
    expect(message.excerpt).toBe('作品详情摘要');
    const selectedImages = message.images as CollectedPageImage[];
    expect(selectedImages.map((img) => img.url)).toEqual([
      'https://example.com/a.jpg',
      'https://example.com/b.jpg',
      'https://example.com/c.jpg',
    ]);
    await vi.waitFor(() => expect(root.querySelector('.ff-gallery-backdrop')).toBeNull());
  });

  it('部分保存失败：原面板展示已保存 N / 未保存 M 与稍后，仅重试失败项且不重提成功项', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    const root = shadow();
    const saveBtn = () => root.querySelector<HTMLButtonElement>('[data-role="save"]')!;
    const cancelBtn = () =>
      Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-gallery-actions button')).find(
        (btn) => btn.textContent === '取消' || btn.textContent === '稍后',
      )!;
    root.querySelector<HTMLButtonElement>('[data-role="select-all"]')!.click();
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 3 张原图');

    const sentUrls: string[][] = [];
    let call = 0;
    saveReply = (message) => {
      call += 1;
      const chosen = message.images as Array<{ url: string }>;
      sentUrls.push(chosen.map((item) => item.url));
      if (call === 1) {
        return {
          ok: false,
          outcome: 'partial',
          title: '图片保存结果',
          savedCount: 2,
          unsavedCount: 1,
          retryable: true,
          retryImages: [
            { url: 'https://example.com/c.jpg', alt: 'C', caption: '', width: 500, height: 500 },
          ],
          reason: '图片地址无效或已失效（可能需要登录或稍后再试）',
        };
      }
      return { ok: true, outcome: 'saved' };
    };
    saveBtn().click();
    await vi.waitFor(() => expect(root.querySelector<HTMLElement>('.ff-gallery-result')?.hidden).toBe(false));
    expect(sentUrls).toEqual([
      ['https://example.com/a.jpg', 'https://example.com/b.jpg', 'https://example.com/c.jpg'],
    ]);
    expect(root.querySelector('.ff-gallery-result-title')?.textContent).toBe('图片保存结果');
    const desc = root.querySelector('.ff-gallery-result-desc')?.textContent ?? '';
    expect(desc).toContain('已保存 2 张，未保存 1 张');
    expect(desc).toContain('图片地址无效或已失效');
    expect(desc).toContain('重试未保存的 1 张');
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已保存 2 张，未保存 1 张');
    expect(saveBtn().textContent).toBe('重试 1 张');
    expect(saveBtn().hidden).toBe(false);
    expect(cancelBtn().textContent).toBe('稍后');
    // 结果态锁定原选择与筛选，避免把已成功图片重新提交。
    expect(root.querySelector<HTMLButtonElement>('[data-role="select-all"]')?.disabled).toBe(true);
    expect(root.querySelector<HTMLButtonElement>('[data-role="invert"]')?.disabled).toBe(true);
    const firstTile = root.querySelector<HTMLButtonElement>('.ff-pk-item')!;
    firstTile.click();
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已保存 2 张，未保存 1 张');

    saveBtn().click();
    await vi.waitFor(() => expect(root.querySelector('.ff-gallery-backdrop')).toBeNull());
    expect(sentUrls).toHaveLength(2);
    expect(sentUrls[1]).toEqual(['https://example.com/c.jpg']);
    await vi.waitFor(() =>
      expect(shadow().querySelector('.ff-toast')?.textContent ?? '').toContain(
        '已将选中的 3 张原图存入 Fullfold',
      ),
    );
  });

  it('重试再次部分失败只累计未保存剩余项，不再带入之前成功项；稍后关闭不保留重试状态', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    let root = shadow();
    const saveBtn = () => root.querySelector<HTMLButtonElement>('[data-role="save"]')!;
    root.querySelector<HTMLButtonElement>('[data-role="select-all"]')!.click();
    const sentUrls: string[][] = [];
    let call = 0;
    saveReply = (message) => {
      call += 1;
      const chosen = message.images as Array<{ url: string }>;
      sentUrls.push(chosen.map((item) => item.url));
      if (call === 1) {
        return {
          ok: false,
          outcome: 'partial',
          savedCount: 1,
          unsavedCount: 2,
          retryable: true,
          retryImages: [
            { url: 'https://example.com/b.jpg', alt: 'B', caption: '', width: 800, height: 600 },
            { url: 'https://example.com/c.jpg', alt: 'C', caption: '', width: 500, height: 500 },
          ],
          reason: 'http_404',
        };
      }
      if (call === 2) {
        return {
          ok: false,
          outcome: 'partial',
          savedCount: 1,
          unsavedCount: 1,
          retryable: true,
          retryImages: [
            { url: 'https://example.com/c.jpg', alt: 'C', caption: '', width: 500, height: 500 },
          ],
          reason: 'http_404',
        };
      }
      return { ok: true, outcome: 'saved' };
    };
    saveBtn().click();
    await vi.waitFor(() => expect(root.querySelector<HTMLElement>('.ff-gallery-result')?.hidden).toBe(false));
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已保存 1 张，未保存 2 张');
    expect(saveBtn().textContent).toBe('重试 2 张');
    saveBtn().click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已保存 2 张，未保存 1 张'),
    );
    expect(sentUrls[1]).toEqual(['https://example.com/b.jpg', 'https://example.com/c.jpg']);
    expect(saveBtn().textContent).toBe('重试 1 张');
    saveBtn().click();
    await vi.waitFor(() => expect(sentUrls).toHaveLength(3));
    expect(sentUrls[2]).toEqual(['https://example.com/c.jpg']);
    await vi.waitFor(() => expect(root.querySelector('.ff-gallery-backdrop')).toBeNull());

    // 重新打开是全新状态：不继承上次选择或重试集合。
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    root = shadow();
    expect(root.querySelector<HTMLElement>('.ff-gallery-result')?.hidden).toBe(true);
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 0 张原图');
    expect(root.querySelector<HTMLButtonElement>('[data-role="save"]')?.disabled).toBe(true);
  });

  it('拿不到可唯一定位的失败项时展示未保存计数但禁用重试，不提供全量重提入口', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    const root = shadow();
    root.querySelector<HTMLButtonElement>('[data-role="select-all"]')!.click();
    saveReply = {
      ok: false,
      outcome: 'partial',
      savedCount: 2,
      unsavedCount: 1,
      retryable: false,
      retryImages: [],
      reason: '桌面端没有返回未保存图片的明细',
    };
    const saveBtn = root.querySelector<HTMLButtonElement>('[data-role="save"]')!;
    saveBtn.click();
    await vi.waitFor(() => expect(root.querySelector<HTMLElement>('.ff-gallery-result')?.hidden).toBe(false));
    const desc = root.querySelector('.ff-gallery-result-desc')?.textContent ?? '';
    expect(desc).toContain('已保存 2 张，未保存 1 张');
    expect(desc).toContain('重新选择未保存的图片');
    expect(saveBtn.hidden).toBe(true);
    expect(saveBtn.disabled).toBe(true);
    const cancelBtn = Array.from(
      root.querySelectorAll<HTMLButtonElement>('.ff-gallery-actions button'),
    ).find((btn) => btn.textContent === '稍后')!;
    cancelBtn.click();
    await vi.waitFor(() => expect(root.querySelector('.ff-gallery-backdrop')).toBeNull());
  });

  it('关闭画廊后旧请求迟到回包不写入新打开的画廊', async () => {
    const pending: { resolve?: (value: Record<string, unknown>) => void } = {};
    saveReply = () =>
      new Promise<Record<string, unknown>>((resolve) => {
        pending.resolve = resolve;
      });
    const { closeActiveGallery, openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    let root = shadow();
    root.querySelector<HTMLButtonElement>('[data-role="select-all"]')!.click();
    root.querySelector<HTMLButtonElement>('[data-role="save"]')!.click();
    await vi.waitFor(() => expect(sent.some((msg) => msg.type === MSG_GALLERY_SAVE)).toBe(true));
    // 页面内其他入口 closeActiveGallery 后重新打开画廊，旧回包必须被丢弃。
    closeActiveGallery();
    saveReply = { ok: true, outcome: 'saved' };
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
    });
    root = shadow();
    pending.resolve?.({
      ok: false,
      outcome: 'partial',
      savedCount: 2,
      unsavedCount: 1,
      retryable: true,
      retryImages: [
        { url: 'https://example.com/c.jpg', alt: 'C', caption: '', width: 500, height: 500 },
      ],
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(root.querySelector<HTMLElement>('.ff-gallery-result')?.hidden).toBe(true);
    expect(root.querySelector('.ff-gallery-count')?.textContent).toBe('已选 0 张原图');
  });

  it('Esc 关闭画廊并移除空 Shadow host（零残留）', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({ images: images(), pageUrl: 'https://example.com/post', pageTitle: '示例' });
    expect(shadow().querySelector('.ff-gallery-backdrop')).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
  });
});

describe('区域截图（页面内浮层）', () => {
  it('纯自由拉框：无智能吸附与悬停高亮，尺寸标干净，底栏仅取消/复制/存到 Fullfold，Esc 退出', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    const label = root.querySelector<HTMLElement>('.ff-size-label')!;
    const bar = root.querySelector<HTMLElement>('.ff-crop-bar')!;
    const hint = root.querySelector<HTMLElement>('.ff-shot-hint')!;
    expect(overlay).not.toBeNull();
    expect(root.querySelector('.ff-shot-hover')).toBeNull();
    expect(root.textContent).not.toContain('智能吸附');
    expect(hint.textContent).toContain('拖动框选区域 · Esc 取消');
    expect(Array.from(bar.querySelectorAll('button')).map((btn) => btn.textContent)).toEqual([
      '取消',
      '复制',
      '存到 Fullfold',
    ]);
    expect(bar.querySelectorAll('button')[0]?.className).toBe('ff-btn-ghost');
    expect(bar.querySelectorAll('button')[1]?.className).toBe('ff-btn-sec');
    expect(bar.querySelectorAll('button')[2]?.className).toBe('ff-btn-ink');
    expect(root.textContent).not.toContain('模拟保存');
    expect(root.textContent).not.toContain('mockCopy');

    // 悬停不再产生吸附高亮或尺寸徽章。
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 120, clientY: 90, bubbles: true }));
    expect(label.style.display).toBe('none');
    expect(bar.style.display).toBe('none');

    // 按住拖拽自由拉框：从左下拖到右上同样归一化，尺寸徽章只显示像素尺寸。
    overlay.dispatchEvent(
      new MouseEvent('mousedown', {
        clientX: 720,
        clientY: 480,
        button: 0,
        bubbles: true,
        cancelable: true,
      }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(
      new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }),
    );
    expect(label.textContent).toBe('500 × 320');
    expect(label.textContent).not.toContain('智能吸附');
    expect(bar.style.display).toBe('inline-flex');
    const selection = root.querySelector<HTMLElement>('.ff-shot-selection')!;
    expect(selection.style.width).toBe('500px');
    expect(selection.style.height).toBe('320px');
    // 底栏贴在选区右下方，不超出视口右缘。
    expect(bar.style.display).toBe('inline-flex');
    expect(parseFloat(bar.style.left)).toBeLessThanOrEqual(1024 - 8);
    expect(parseFloat(bar.style.left)).toBeGreaterThanOrEqual(8);

    // Esc 退出并零残留。
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    handle.close();
  });

  it('扩展更新后重新框选：清掉旧遮罩只留一个选区，提示图标用内联官方图标', async () => {
    const { showToast } = await import('../src/content/ui');
    const toast = showToast('截图没有完成', { error: true });
    const toastIcon = shadow().querySelector<HTMLImageElement>('.ff-toast img')!;
    expect(toastIcon.getAttribute('src')).toBe(BRAND_ICON_DATA_URL);
    toastIcon.dispatchEvent(new Event('error'));
    expect(toastIcon.getAttribute('src')).toBe(BRAND_ICON_FALLBACK_DATA_URL);
    toastIcon.dispatchEvent(new Event('error'));
    expect(toastIcon.hasAttribute('src')).toBe(false);
    expect(toastIcon.classList.contains('ff-brand-icon-missing')).toBe(true);
    toast.close();

    const { startRegionCapture } = await import('../src/content/screenshot');
    const stale = document.createElement('div');
    stale.className = 'ff-shot-overlay';
    stale.textContent = '旧版本遗留遮罩';
    shadow().querySelector('.ff-fixed-layer')!.append(stale);
    const handle = startRegionCapture();
    const root = shadow();
    expect(root.querySelectorAll('.ff-shot-overlay')).toHaveLength(1);
    expect(root.textContent).not.toContain('旧版本遗留遮罩');
    expect(root.querySelector('.ff-shot-hint .ff-brand-icon')?.getAttribute('src')).toBe(
      BRAND_ICON_DATA_URL,
    );
    handle.close();
    expect(document.getElementById('fullfold-content-root')).toBeNull();
  });
});

  it('选区后滚动/缩放/改视口会清掉失效选区并提示重新框选，不发起截图', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('block');

    setWindowMetric('innerWidth', 900);
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(sent.filter((msg) => msg.type === MSG_CAPTURE_VISIBLE)).toHaveLength(0);
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    expect(copyBtn.disabled).toBe(false);
    handle.close();
  });

  it('截图期间视口变化丢弃画面、清选区并提示重选', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    duringCapture = () => setWindowMetric('innerWidth', 900);
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(sent.filter((msg) => msg.type === MSG_CAPTURE_VISIBLE)).toHaveLength(1);
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    expect(copyBtn.disabled).toBe(false);
    handle.close();
  });

  it('截图失败（权限等）保留有效选区，不无故丢弃', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    captureReply = {
      ok: false,
      code: 'permission',
      error: "Either the '<all_urls>' or 'activeTab' permission is required.",
    };
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('工具栏'),
    );
    const selection = root.querySelector<HTMLElement>('.ff-shot-selection')!;
    expect(selection.style.display).toBe('block');
    expect(selection.style.width).toBe('500px');
    expect(copyBtn.disabled).toBe(false);
    handle.close();
  });

  it('解码期间视口变化仍用截图时刻的坐标系裁切，不错位', async () => {
    class FakeImage {
      naturalWidth = 2048;
      naturalHeight = 1536;
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      set src(_value: string) {
        setTimeout(() => {
          // 解码期间视口缩小：裁切必须仍用截图时的 1024×768 与位图 2048×1536 映射。
          setWindowMetric('innerWidth', 500);
          setWindowMetric('innerHeight', 375);
          this.onload?.();
        }, 0);
      }
    }
    vi.stubGlobal('Image', FakeImage);
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      drawImage,
      imageSmoothingEnabled: false,
      imageSmoothingQuality: 'high',
    } as unknown as CanvasRenderingContext2D);
    vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((cb: BlobCallback) => {
      cb(new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' }));
    });
    setWindowMetric('devicePixelRatio', 2);

    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    const saveBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '存到 Fullfold',
    )!;
    saveBtn.click();
    await vi.waitFor(() =>
      expect(sent.some((msg) => msg.type === MSG_SAVE_SCREENSHOT)).toBe(true),
    );
    expect(drawImage).toHaveBeenCalledTimes(1);
    const args = drawImage.mock.calls[0]!;
    expect(args.slice(1, 5)).toEqual([440, 320, 1000, 640]);
    handle.close();
  });

  it('滚动/缩放后方向键微调先校验旧快照，不把过期选框重标有效', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.width).toBe('500px');

    // 正常未变视口：方向键微调有效。
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.left).toBe('221px');
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.width).toBe('500px');

    // 缩放后按方向键：必须识别旧快照失效，而不是挪 1px 后重新盖上新快照。
    setWindowMetric('innerWidth', 900);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    handle.close();
  });

  it('滚动/缩放后拖角微调先校验旧快照，过期选框不能借拖角恢复有效', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    let handle = startRegionCapture();
    let root = shadow();
    let overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    setWindowMetric('innerWidth', 900);
    const handleEl = root.querySelector<HTMLElement>('.ff-handle.se')!;
    handleEl.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    handle.close();

    // 拖角过程中视口变化：mousemove 即失效，不能继续按旧框微调。
    resetMetrics();
    handle = startRegionCapture();
    root = shadow();
    overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    const corner = root.querySelector<HTMLElement>('.ff-handle.se')!;
    corner.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    setWindowMetric('innerWidth', 900);
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 680, clientY: 440, bubbles: true }));
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 680, clientY: 440, button: 0, bubbles: true }));
    handle.close();
  });

  it('松手前视口变化会让新选框失效，不能把过期选框重标为有效', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 300, clientY: 300, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 500, clientY: 400, bubbles: true }));
    setWindowMetric('innerWidth', 900);
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 500, clientY: 400, button: 0, bubbles: true }));
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    expect(sent.filter((msg) => msg.type === MSG_CAPTURE_VISIBLE)).toHaveLength(0);
    handle.close();
  });

  it('缺少 runtime.sendMessage API 时安全报不支持并保留选区，不抛未捕获异常', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, button: 0, bubbles: true }));
    (chrome.runtime as unknown as Record<string, unknown>).sendMessage = undefined;
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('不支持截取可见视口'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('block');
    expect(copyBtn.disabled).toBe(false);
    handle.close();
  });

  it('捏合缩放 2x 与非零偏移时按实际可视区域裁切，不按布局视口裁错', async () => {
    class FakeImage {
      naturalWidth = 2048;
      naturalHeight = 1536;
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      set src(_value: string) {
        setTimeout(() => this.onload?.(), 0);
      }
    }
    vi.stubGlobal('Image', FakeImage);
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      drawImage,
      imageSmoothingEnabled: false,
      imageSmoothingQuality: 'high',
    } as unknown as CanvasRenderingContext2D);
    vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((cb: BlobCallback) => {
      cb(new Blob([new Uint8Array([137, 80, 78, 71])], { type: 'image/png' }));
    });
    setWindowMetric('devicePixelRatio', 2);
    setVisualViewport({
      scale: 2,
      width: 512,
      height: 384,
      offsetLeft: 100,
      offsetTop: 50,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    });

    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, bubbles: true }));
    const saveBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '存到 Fullfold',
    )!;
    saveBtn.click();
    await vi.waitFor(() =>
      expect(sent.some((msg) => msg.type === MSG_SAVE_SCREENSHOT)).toBe(true),
    );
    expect(drawImage).toHaveBeenCalledTimes(1);
    expect(drawImage.mock.calls[0]!.slice(1, 5)).toEqual([480, 440, 1568, 1096]);
    handle.close();
  });

  it('缩放信息自相矛盾时拒绝裁切并清掉选区，不拷贝也不保存错图', async () => {
    class FakeImage {
      naturalWidth = 2048;
      naturalHeight = 1536;
      onload: (() => void) | null = null;
      onerror: (() => void) | null = null;
      set src(_value: string) {
        setTimeout(() => this.onload?.(), 0);
      }
    }
    vi.stubGlobal('Image', FakeImage);
    const drawImage = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
      drawImage,
      imageSmoothingEnabled: false,
      imageSmoothingQuality: 'high',
    } as unknown as CanvasRenderingContext2D);
    setWindowMetric('devicePixelRatio', 2);
    setVisualViewport({
      scale: 2,
      width: 1024,
      height: 768,
      offsetLeft: 0,
      offsetTop: 0,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    });
    const clipboardWrite = vi.fn(async () => undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { write: clipboardWrite },
    });

    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, bubbles: true }));
    const copyBtn = Array.from(root.querySelectorAll<HTMLButtonElement>('.ff-crop-bar button')).find(
      (btn) => btn.textContent === '复制',
    )!;
    copyBtn.click();
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(drawImage).not.toHaveBeenCalled();
    expect(clipboardWrite).not.toHaveBeenCalled();
    expect(sent.some((msg) => msg.type === MSG_SAVE_SCREENSHOT)).toBe(false);
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    handle.close();
  });

  it('滚动后方向键微调先校验旧快照，不把过期选框重标有效', async () => {
    const { startRegionCapture } = await import('../src/content/screenshot');
    const handle = startRegionCapture();
    const root = shadow();
    const overlay = root.querySelector<HTMLElement>('.ff-shot-overlay')!;
    overlay.dispatchEvent(
      new MouseEvent('mousedown', { clientX: 720, clientY: 480, button: 0, bubbles: true, cancelable: true }),
    );
    document.dispatchEvent(new MouseEvent('mousemove', { clientX: 220, clientY: 160, bubbles: true }));
    document.dispatchEvent(new MouseEvent('mouseup', { clientX: 220, clientY: 160, bubbles: true }));
    setWindowMetric('scrollY', 120);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    await vi.waitFor(() =>
      expect(root.querySelector('.ff-toast')?.textContent ?? '').toContain('重新框选'),
    );
    expect(root.querySelector<HTMLElement>('.ff-shot-selection')?.style.display).toBe('none');
    handle.close();
  });

function dragEvent(type: string, x = 0, y = 0, extra: Record<string, unknown> = {}): Event {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, 'clientX', { value: x });
  Object.defineProperty(event, 'clientY', { value: y });
  for (const [key, value] of Object.entries(extra)) Object.defineProperty(event, key, { value });
  return event;
}

function pointerDown(x: number, y: number, target: Element = document.body): void {
  target.dispatchEvent(
    new MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: x, clientY: y }),
  );
}

describe('拖拽存原图与 Alt+右键（页面内浮层）', () => {
  it('只有图片拖拽才浮出第 3 版定点接收区，图标为内联官方图标；取消后零残留', async () => {
    document.body.innerHTML =
      '<div id="box"><img id="pic" src="https://pbs.twimg.com/media/Abc?format=jpg&name=small" srcset="https://pbs.twimg.com/media/Abc?format=jpg&name=small 400w, https://pbs.twimg.com/media/Abc?format=jpg&name=large 1600w"><span id="text">拖选文字</span></div>';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();

    // 普通文字拖拽：不出现任何浮层，也不阻止默认行为。
    const textDrag = dragEvent('dragstart');
    document.getElementById('text')!.dispatchEvent(textDrag);
    expect(textDrag.defaultPrevented).toBe(false);
    expect(
      document.getElementById('fullfold-content-root')?.shadowRoot?.querySelector('.ff-dock') ?? null,
    ).toBeNull();

    // 图片拖拽：接收区定在起拖点右上方，不再贴视口右上角。
    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    const setDragImage = vi.fn();
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage } }));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock).not.toBeNull();
    expect(dock.textContent).toContain('存入 Fullfold');
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('存入 Fullfold');
    const icon = shadow().querySelector<HTMLImageElement>('.ff-dock .ff-brand-icon')!;
    expect(icon.getAttribute('src')).toBe(BRAND_ICON_DATA_URL);
    expect(BRAND_ICON_DATA_URL.startsWith('data:image/png;base64,')).toBe(true);
    const expected = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    expect(dock.style.left).toBe(`${expected.left}px`);
    expect(dock.style.top).toBe(`${expected.top}px`);
    expect(dock.style.transformOrigin).toBe('left bottom');
    const css = shadow().querySelector('style')?.textContent ?? '';
    expect(css).toMatch(/\.ff-dock\s*\{[^}]*width:\s*152px;[^}]*height:\s*54px;[^}]*border-radius:\s*15px;/s);
    expect(css).not.toMatch(/\.ff-dock\s*\{[^}]*top:\s*12px;[^}]*right:\s*16px;/s);
    expect(css).toMatch(/\.ff-drag-ghost\s*\{[^}]*width:\s*45px;[^}]*height:\s*45px;/s);
    expect(css).toMatch(/\.ff-dock\.hot\s*\{[^}]*transform:\s*scale\(1\.035\);/s);
    // 方案 B：起拖浅蓝描边，进入接收区后实心蓝底白字 + 半透明白外圈；保存/反馈状态不受影响。
    expect(css).toMatch(
      /\.ff-dock:not\(\.hot\):not\(\.saving\):not\(\.done\):not\(\.queued\):not\(\.error\)\s*\{[^}]*color:\s*#084cbf;[^}]*background:\s*#edf5ff;[^}]*inset 0 0 0 1\.5px #4086ff,[^}]*0 0 0 1px rgba\(255, 255, 255, 0\.8\);/s,
    );
    expect(css).toMatch(
      /\.ff-dock\.hot\s*\{[^}]*background:\s*#105eff;[^}]*color:\s*#ffffff;[^}]*0 0 0 3px rgba\(255, 255, 255, 0\.72\);/s,
    );

    // 原生拖影换为 45px 缩略图（覆盖浏览器巨型原图）。
    expect(setDragImage).toHaveBeenCalledTimes(1);
    const ghost = setDragImage.mock.calls[0]![0] as HTMLElement;
    expect(ghost.className).toBe('ff-drag-ghost');
    expect(ghost.querySelector('img')?.getAttribute('src')).toBe(
      'https://pbs.twimg.com/media/Abc?format=jpg&name=small',
    );

    // 取消拖拽：接收区与 45px 缩略图移除且移除空 Shadow host，零残留。
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // Alt+右键图片：阻止默认菜单并解析 X 原图（name=orig）。
    const event = new MouseEvent('contextmenu', {
      bubbles: true,
      cancelable: true,
      altKey: true,
      clientX: 120,
      clientY: 160,
    });
    pic.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(true));
    const message = sent.find((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)!;
    expect(message.url).toBe('https://pbs.twimg.com/media/Abc?format=jpg&name=orig');
    expect(message.alt).toBe('');
  });

  it('拖入变蓝并把图标换成拖图缩略图、文案「松开保存」；移出复原；只在区内松手保存一次', async () => {
    document.body.innerHTML =
      '<a id="link" href="https://example.com/full.jpg"><picture><source srcset="https://example.com/big.jpg 2400w"><img id="pic" src="https://example.com/small.jpg" srcset="https://example.com/big.jpg 2400w"></picture></a>';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();

    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock).not.toBeNull();
    expect(dock.textContent).toContain('存入 Fullfold');
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);

    // 拖到接收区外：不拦截页面拖放，不高亮。
    const outside = dragEvent('dragover', l.left - 40, l.top - 40);
    document.dispatchEvent(outside);
    expect(outside.defaultPrevented).toBe(false);
    expect(dock.classList.contains('hot')).toBe(false);
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('存入 Fullfold');

    // 在区外松手：不保存，随后 dragend 彻底收起。
    const dropOutside = dragEvent('drop', l.left - 40, l.top - 40);
    document.dispatchEvent(dropOutside);
    expect(dropOutside.defaultPrevented).toBe(false);
    expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(false);
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // 重新起拖并悬入接收区：变蓝、图标换成拖图缩略图、文案变「松开保存」。
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const dock2 = shadow().querySelector<HTMLElement>('.ff-dock')!;
    const over = dragEvent('dragover', l.left + 40, l.top + 20);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(true);
    expect(dock2.classList.contains('hot')).toBe(true);
    expect(dock2.querySelector('.ff-dock-title')?.textContent).toBe('松开保存');
    expect(dock2.querySelector<HTMLImageElement>('.ff-dock-icon')?.getAttribute('src')).toBe(
      'https://example.com/small.jpg',
    );

    // 移出：复原浅蓝描边与正式图标、「存入 Fullfold」。
    const leave = dragEvent('dragover', l.left + l.width + 30, l.top + 20);
    document.dispatchEvent(leave);
    expect(leave.defaultPrevented).toBe(false);
    expect(dock2.classList.contains('hot')).toBe(false);
    expect(dock2.querySelector('.ff-dock-title')?.textContent).toBe('存入 Fullfold');
    expect(dock2.querySelector<HTMLImageElement>('.ff-dock-icon')?.getAttribute('src')).toBe(
      BRAND_ICON_DATA_URL,
    );

    // 再次悬入并于区内松手：保存一次，接收区就地展示保存中 → 已存原图。
    document.dispatchEvent(dragEvent('dragover', l.left + 40, l.top + 20));
    const dropInside = dragEvent('drop', l.left + 40, l.top + 20);
    document.dispatchEvent(dropInside);
    expect(dropInside.defaultPrevented).toBe(true);
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    await vi.waitFor(() => expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1));
    const message = sent.find((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)!;
    expect(message.url).toBe('https://example.com/full.jpg');
    await vi.waitFor(() =>
      expect(shadow().querySelector('.ff-dock')?.textContent).toContain('已存原图'),
    );
    expect(shadow().querySelector('.ff-dock')?.classList.contains('done')).toBe(true);
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1);

    // 自动淡出后移除空 Shadow host，零残留。
    await vi.waitFor(() => expect(document.getElementById('fullfold-content-root')).toBeNull(), {
      timeout: 3500,
    });
  });

  it('旧端格式转换长文案在接收区内换行展示，不以 504px 单行溢出视口', async () => {
    const longNote =
      '格式已转换：当前桌面端无法保留特殊格式原图，已将 1 张转为 WebP 保存（降级，原图未保留）';
    saveReply = { ok: true, outcome: 'saved', degraded: true, note: longNote };
    document.body.innerHTML = '<img id="pic" src="https://example.com/old.avif">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    document.dispatchEvent(dragEvent('drop', l.left + 20, l.top + 20));
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('done')).toBe(true));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.classList.contains('long')).toBe(true);
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe(longNote);
    const css = shadow().querySelector('style')?.textContent ?? '';
    expect(css).toMatch(
      /\.ff-dock\.done\.long\s*\{[^}]*width:\s*152px;[^}]*max-width:\s*calc\(100vw - 28px\);[^}]*height:\s*auto;/s,
    );
    expect(css).toMatch(
      /\.ff-dock\.done\.long \.ff-dock-title\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s,
    );
  });

  it('保存失败如实显示错误且不报已存原图', async () => {
    saveReply = { ok: false, message: '原网页拒绝了这次图片访问。' };
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    document.dispatchEvent(dragEvent('drop', l.left + 20, l.top + 20));
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('error')).toBe(true));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('原网页拒绝了这次图片访问。');
    expect(dock.textContent).not.toContain('已存原图');
    expect(dock.classList.contains('done')).toBe(false);
  });

  it('Esc、拖出窗口与关闭开关均彻底收起且不拦截网页普通拖放', async () => {
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);

    // Esc 取消
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    expect(shadow().querySelector('.ff-dock')).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    document.dispatchEvent(new Event('dragend', { bubbles: true }));

    // 拖出窗口（dragleave relatedTarget=null）
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    document.dispatchEvent(dragEvent('dragleave', 0, 0, { relatedTarget: null }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    document.dispatchEvent(new Event('dragend', { bubbles: true }));

    // 关闭拖拽开关：不起接收区、不 preventDefault。
    mod.setDragSaveEnabled(false);
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    const over = dragEvent('dragover', l.left + 20, l.top + 20);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(false);
    mod.setDragSaveEnabled(true);
  });

  it('排队结果只显示已暂存，不宣称已存原图；已有/未知分别显示且不重复发送', async () => {
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const dropOnce = () => {
      pointerDown(200, 300, pic);
      pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
      document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
      document.dispatchEvent(dragEvent('drop', l.left + 20, l.top + 20));
      document.dispatchEvent(new Event('dragend', { bubbles: true }));
    };

    saveReply = { ok: true, outcome: 'queued' };
    dropOnce();
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('queued')).toBe(true));
    let dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('已暂存，打开 Fullfold 后自动存入');
    expect(dock.classList.contains('done')).toBe(false);
    expect(dock.textContent).not.toContain('已存原图');
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1);
    mod.setDragSaveEnabled(false);
    mod.setDragSaveEnabled(true);

    saveReply = { ok: true, outcome: 'exists' };
    dropOnce();
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('done')).toBe(true));
    dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('已在库中');
    expect(dock.textContent).not.toContain('已存原图');
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);
    mod.setDragSaveEnabled(false);
    mod.setDragSaveEnabled(true);

    saveReply = {
      ok: false,
      outcome: 'unknown',
      detail: '桌面端没有确认保存结果，请稍后重试。',
    };
    dropOnce();
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('error')).toBe(true));
    dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe(
      '桌面端没有确认保存结果，请稍后重试。',
    );
    expect(dock.textContent).not.toContain('已存原图');
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(3);
  });

  it('消息口中断按连接中断提示，不误报扩展更新，也不报已存原图', async () => {
    sendFailure = new Error('The message port closed before a response was received.');
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    document.dispatchEvent(dragEvent('drop', l.left + 20, l.top + 20));
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('error')).toBe(true));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe(
      '与后台的连接中断，请稍后重试；若仍失败请刷新页面。',
    );
    expect(dock.textContent).not.toContain('已存原图');
    expect(dock.textContent).not.toContain('更新');
  });

  it('真实扩展上下文失效仍提示插件已更新/重载', async () => {
    sendFailure = new Error('Extension context invalidated.');
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    document.dispatchEvent(dragEvent('drop', l.left + 20, l.top + 20));
    await vi.waitFor(() => expect(shadow().querySelector('.ff-dock')?.classList.contains('error')).toBe(true));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe(
      '插件刚更新或重载过，请刷新页面后重试。',
    );
  });

  it('蓝区放大后的可见边缘也能松手保存，移出放大边缘会复原', async () => {
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    const hot = hotDropTargetRect(l);
    const edgeX = hot.left + hot.width - 1;
    const edgeY = l.top + l.height / 2;
    expect(edgeX).toBeGreaterThan(l.left + l.width);

    // 先进入原始接收区变蓝。
    let over = dragEvent('dragover', l.left + 20, l.top + 20);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(true);
    expect(dock.classList.contains('hot')).toBe(true);

    // 移到蓝区放大后的最外沿（仍在可见蓝区内、但超出原布局矩形）：保持可收。
    over = dragEvent('dragover', edgeX, edgeY);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(true);
    expect(dock.classList.contains('hot')).toBe(true);

    // 移出放大后的蓝区：复原白底。
    over = dragEvent('dragover', hot.left + hot.width + 2, edgeY);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(false);
    expect(dock.classList.contains('hot')).toBe(false);

    // 再次悬入并在蓝区放大边缘松手：只保存一次。
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    document.dispatchEvent(dragEvent('dragover', edgeX, edgeY));
    const drop = dragEvent('drop', edgeX, edgeY);
    document.dispatchEvent(drop);
    expect(drop.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1));
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
  });

  it('图标与拖影缩略图解码失败逐级降级：官方图标 → 32px 图标 → 中性占位', async () => {
    document.body.innerHTML = '<img id="pic" src="https://example.com/missing.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    pointerDown(200, 300, pic);
    const setDragImage = vi.fn();
    pic.dispatchEvent(dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage } }));
    const ghost = setDragImage.mock.calls[0]![0] as HTMLElement;
    expect(ghost.style.backgroundImage).toContain('data:image/png;base64,');
    const ghostImg = ghost.querySelector('img')!;
    ghostImg.dispatchEvent(new Event('error'));
    expect(ghostImg.getAttribute('src')).toBe(BRAND_ICON_DATA_URL);
    ghostImg.dispatchEvent(new Event('error'));
    expect(ghostImg.getAttribute('src')).toBe(BRAND_ICON_FALLBACK_DATA_URL);
    ghostImg.dispatchEvent(new Event('error'));
    expect(ghostImg.hasAttribute('src')).toBe(false);
    expect(ghostImg.classList.contains('ff-brand-icon-missing')).toBe(true);

    const l = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    document.dispatchEvent(dragEvent('dragover', l.left + 20, l.top + 20));
    const dockIcon = shadow().querySelector<HTMLImageElement>('.ff-dock-icon')!;
    expect(dockIcon.getAttribute('src')).toBe('https://example.com/missing.jpg');
    dockIcon.dispatchEvent(new Event('error'));
    expect(dockIcon.getAttribute('src')).toBe(BRAND_ICON_DATA_URL);
    dockIcon.dispatchEvent(new Event('error'));
    expect(dockIcon.getAttribute('src')).toBe(BRAND_ICON_FALLBACK_DATA_URL);
    dockIcon.dispatchEvent(new Event('error'));
    expect(dockIcon.hasAttribute('src')).toBe(false);
    expect(dockIcon.classList.contains('ff-brand-icon-missing')).toBe(true);
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
  });

  it('同一图片保存进行中时重复 Alt+右键不重复发送，也不顶掉等待提示', async () => {
    let release!: () => void;
    sendGate = new Promise<void>((resolve) => {
      release = resolve;
    });
    document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    const pic = document.getElementById('pic')!;
    const altRightClick = () =>
      pic.dispatchEvent(
        new MouseEvent('contextmenu', {
          bubbles: true,
          cancelable: true,
          altKey: true,
          clientX: 120,
          clientY: 160,
        }),
      );
    altRightClick();
    altRightClick();
    await vi.waitFor(() =>
      expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1),
    );
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(1);
    expect(shadow().querySelector('.ff-toast')?.textContent).toContain('正在获取高清原图');
    sendGate = null;
    release();
    await vi.waitFor(() =>
      expect(shadow().querySelector('.ff-toast')?.textContent).toContain('已存入 Fullfold'),
    );
  });

  it('链接指向 MediaWiki 文件描述页时不误当图片直链，仍取 srcset 高清原图', async () => {
    document.body.innerHTML =
      '<a href="https://en.wikipedia.org/wiki/File:Cat.jpg"><img id="wiki-pic" src="//upload.wikimedia.org/thumb.jpg" srcset="https://upload.wikimedia.org/thumb.jpg 1.5x, https://upload.wikimedia.org/full.jpg 2x"></a>';
    const { extractImageInfo } = await import('../src/content/imageInfo');
    const info = extractImageInfo(document.getElementById('wiki-pic'));
    expect(info?.url).toBe('https://upload.wikimedia.org/full.jpg');
  });
});
