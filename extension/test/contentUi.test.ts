// @vitest-environment jsdom
/**
 * content script 页面内浮层回归：挑图画廊默认不勾选、支持筛选/全选/反选并只保存勾选项；
 * 拖拽胶囊只在图片拖拽时出现、取消后零残留；Alt+右键拦截菜单并请求保存原图。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CollectedPageImage } from '../src/lib/collect';
import { MSG_GALLERY_SAVE, MSG_SAVE_PAGE_IMAGE } from '../src/lib/contentMessages';

const sent: Array<Record<string, unknown>> = [];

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

describe('拖拽存原图与 Alt+右键（页面内浮层）', () => {
  it('只有图片拖拽才浮出胶囊，取消拖拽后零残留；Alt+右键图片解密原图并请求保存', async () => {
    document.body.innerHTML =
      '<div id="box"><img id="pic" src="https://pbs.twimg.com/media/Abc?format=jpg&name=small" srcset="https://pbs.twimg.com/media/Abc?format=jpg&name=small 400w, https://pbs.twimg.com/media/Abc?format=jpg&name=large 1600w"><span id="text">拖选文字</span></div>';
    const { installDragSave } = await import('../src/content/dragSave');
    installDragSave();

    // 普通文字拖拽：不出现任何浮层。
    document.getElementById('text')!.dispatchEvent(new Event('dragstart', { bubbles: true }));
    expect(
      document.getElementById('fullfold-content-root')?.shadowRoot?.querySelector('.ff-dock') ?? null,
    ).toBeNull();

    // 图片拖拽：浮出投递胶囊。
    const pic = document.getElementById('pic')!;
    pic.dispatchEvent(new Event('dragstart', { bubbles: true }));
    const dock = shadow().querySelector('.ff-dock');
    expect(dock).not.toBeNull();
    expect(dock?.textContent).toContain('拖入保存到 Fullfold');
    expect(shadow().querySelector('.ff-dock .ff-brand-icon')?.getAttribute('src')).toBe(
      'icons/32.png',
    );

    // 取消拖拽：胶囊移除且移除空 Shadow host，零残留。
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
});
