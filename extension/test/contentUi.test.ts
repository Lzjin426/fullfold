// @vitest-environment jsdom
/**
 * content script 页面内浮层回归：挑图画廊默认不勾选、支持筛选/全选/反选并只保存勾选项；
 * 拖拽胶囊只在图片拖拽时出现、取消后零残留；Alt+右键拦截菜单并请求保存原图。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CollectedPageImage } from '../src/lib/collect';
import { MSG_GALLERY_SAVE, MSG_SAVE_PAGE_IMAGE } from '../src/lib/contentMessages';

const sent: Array<Record<string, unknown>> = [];
let uninstallDragSave: (() => void) | null = null;

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        sent.push(message);
        return { ok: true, outcome: 'saved' };
      },
      onMessage: { addListener: () => undefined },
    },
    storage: {
      local: { get: async () => ({}), set: async () => undefined },
      onChanged: { addListener: () => undefined },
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

beforeEach(() => {
  sent.length = 0;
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
});

describe('挑图画廊（页面内浮层）', () => {
  it('默认「仅高清图」过滤小图标且默认不勾选任何图片；全选/反选/逐张勾选后只保存勾选项', async () => {
    const { openGallery } = await import('../src/content/gallery');
    openGallery({
      images: images(),
      pageUrl: 'https://example.com/post',
      pageTitle: '示例文章',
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
    const selectedImages = message.images as CollectedPageImage[];
    expect(selectedImages.map((img) => img.url)).toEqual([
      'https://example.com/a.jpg',
      'https://example.com/b.jpg',
      'https://example.com/c.jpg',
    ]);
    await vi.waitFor(() => expect(root.querySelector('.ff-gallery-backdrop')).toBeNull());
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
    expect(overlay).not.toBeNull();
    expect(root.querySelector('.ff-shot-hover')).toBeNull();
    expect(root.textContent).not.toContain('智能吸附');
    expect(Array.from(bar.querySelectorAll('button')).map((btn) => btn.textContent)).toEqual([
      '取消',
      '复制',
      '存到 Fullfold',
    ]);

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

    // Esc 退出并零残留。
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    handle.close();
  });
});

describe('拖拽存原图与 Alt+右键（页面内浮层）', () => {
  it('只有图片拖拽才浮出胶囊，取消拖拽后零残留；Alt+右键图片解密原图并请求保存', async () => {
    document.body.innerHTML =
      '<div id="box"><img id="pic" src="https://pbs.twimg.com/media/Abc?format=jpg&name=small" srcset="https://pbs.twimg.com/media/Abc?format=jpg&name=small 400w, https://pbs.twimg.com/media/Abc?format=jpg&name=large 1600w"><span id="text">拖选文字</span></div>';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();

    // 普通文字拖拽：不出现任何浮层。
    document.getElementById('text')!.dispatchEvent(new Event('dragstart', { bubbles: true }));
    expect(
      document.getElementById('fullfold-content-root')?.shadowRoot?.querySelector('.ff-dock') ?? null,
    ).toBeNull();

    // 图片拖拽：在视口右上角浮出接收区。
    const pic = document.getElementById('pic')!;
    pic.dispatchEvent(new Event('dragstart', { bubbles: true }));
    const dock = shadow().querySelector('.ff-dock');
    expect(dock).not.toBeNull();
    expect(dock?.textContent).toContain('松手存入 Fullfold');
    expect(shadow().querySelector('.ff-dock .ff-brand-icon')?.getAttribute('src')).toBe(
      'icons/32.png',
    );
    const css = shadow().querySelector('style')?.textContent ?? '';
    expect(css).toMatch(/\.ff-dock\s*\{[^}]*top:\s*12px;[^}]*right:\s*16px;/s);

    // 取消拖拽：接收区移除且移除空 Shadow host，零残留。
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

  it('链接包裹图片可拖拽命中：悬入右上角高亮、松手提交原图并就地展示成功反馈后淡出', async () => {
    document.body.innerHTML =
      '<a id="link" href="https://example.com/full.jpg"><picture><source srcset="https://example.com/big.jpg 2400w"><img id="pic" src="https://example.com/small.jpg" srcset="https://example.com/big.jpg 2400w"></picture></a>';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();

    const dragEvent = (type: string, x = 0, y = 0): Event => {
      const event = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(event, 'clientX', { value: x });
      Object.defineProperty(event, 'clientY', { value: y });
      return event;
    };

    // 以 <a> 为 dragstart target 也能识别其中图片。
    document.getElementById('link')!.dispatchEvent(dragEvent('dragstart'));
    const dock = shadow().querySelector<HTMLElement>('.ff-dock')!;
    expect(dock).not.toBeNull();
    expect(dock.textContent).toContain('松手存入 Fullfold');
    dock.getBoundingClientRect = () =>
      ({ left: 800, right: 1044, top: 12, bottom: 56, width: 244, height: 44, x: 800, y: 12, toJSON: () => ({}) }) as DOMRect;

    // 悬入接收区：克制就绪反馈。
    const over = dragEvent('dragover', 900, 30);
    document.dispatchEvent(over);
    expect(over.defaultPrevented).toBe(true);
    expect(dock.classList.contains('hot')).toBe(true);
    expect(dock.querySelector('.ff-dock-title')?.textContent).toBe('松手保存原图');

    // 松手：提交后台保存原图，接收区就地切换成功反馈。
    const drop = dragEvent('drop', 900, 30);
    document.dispatchEvent(drop);
    expect(drop.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(sent.some((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toBe(true));
    const message = sent.find((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)!;
    expect(message.url).toBe('https://example.com/full.jpg');
    await vi.waitFor(() =>
      expect(shadow().querySelector('.ff-dock')?.textContent).toContain('已存原图'),
    );
    expect(shadow().querySelector('.ff-dock')?.classList.contains('done')).toBe(true);

    // 自动淡出后移除空 Shadow host，零残留。
    await vi.waitFor(() => expect(document.getElementById('fullfold-content-root')).toBeNull(), {
      timeout: 3500,
    });
  });

  it('链接指向 MediaWiki 文件描述页时不误当图片直链，仍取 srcset 高清原图', async () => {
    document.body.innerHTML =
      '<a href="https://en.wikipedia.org/wiki/File:Cat.jpg"><img id="wiki-pic" src="//upload.wikimedia.org/thumb.jpg" srcset="https://upload.wikimedia.org/thumb.jpg 1.5x, https://upload.wikimedia.org/full.jpg 2x"></a>';
    const { extractImageInfo } = await import('../src/content/imageInfo');
    const info = extractImageInfo(document.getElementById('wiki-pic'));
    expect(info?.url).toBe('https://upload.wikimedia.org/full.jpg');
  });

  it('普通文字拖拽与 Esc 取消都不会残留右上角接收区', async () => {
    document.body.innerHTML = '<p id="text">普通文字</p><img id="pic" src="https://example.com/a.jpg">';
    const mod = await import('../src/content/dragSave');
    uninstallDragSave = mod.uninstallDragSave;
    mod.installDragSave();
    document.getElementById('text')!.dispatchEvent(new Event('dragstart', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    document.getElementById('pic')!.dispatchEvent(new Event('dragstart', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).not.toBeNull();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
  });
});
