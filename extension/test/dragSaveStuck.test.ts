// @vitest-environment jsdom
// @vitest-environment-options { "url": "https://example.com/page" }
/**
 * 回归：拖图/保存视频「正在保存原图…」浮条永久卡死。
 * 覆盖成功、失败、超时、新请求覆盖、用户主动关闭（Esc / ×）五类出口都清理 saving
 * 与 pending 占位，过期回包静默忽略，任意外部 Promise 悬空都不会永久卡住界面。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_SAVE_PAGE_IMAGE } from '../src/lib/contentMessages';
import { layoutDropTarget } from '../src/lib/dragState';

interface Deferred {
  resolve: (value: Record<string, unknown>) => void;
  reject: (error: unknown) => void;
}

let sent: Array<Record<string, unknown>> = [];
let pending: Deferred[] = [];
let uninstall: (() => void) | null = null;

function installChrome(): void {
  vi.stubGlobal('chrome', {
    runtime: {
      getURL: (path: string) => path,
      sendMessage: (message: Record<string, unknown>) => {
        sent.push(message);
        return new Promise<Record<string, unknown>>((resolve, reject) => {
          pending.push({ resolve, reject });
        });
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

function dock(): HTMLElement | null {
  return (
    document
      .getElementById('fullfold-content-root')
      ?.shadowRoot?.querySelector<HTMLElement>('.ff-dock') ?? null
  );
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

async function setup(): Promise<void> {
  const mod = await import('../src/content/dragSave');
  uninstall = mod.uninstallDragSave;
  mod.installDragSave();
}

function dropImage(target: Element, startX = 200, startY = 300): void {
  pointerDown(target, startX, startY);
  target.dispatchEvent(
    dragEvent('dragstart', startX + 20, startY + 10, { dataTransfer: { setDragImage: vi.fn() } }),
  );
  const layout = layoutDropTarget(startX, startY, window.innerWidth, window.innerHeight);
  document.dispatchEvent(dragEvent('dragover', layout.left + 20, layout.top + 20));
  document.dispatchEvent(dragEvent('drop', layout.left + 20, layout.top + 20));
  document.dispatchEvent(new Event('dragend', { bubbles: true }));
}

function altRightClick(target: Element): void {
  target.dispatchEvent(
    new MouseEvent('contextmenu', {
      bubbles: true,
      cancelable: true,
      altKey: true,
      clientX: 120,
      clientY: 160,
    }),
  );
}

/** 让已 resolve 的旧请求走完全部微任务（含 finally 清理）后再断言。 */
function flushTasks(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  sent = [];
  pending = [];
  installChrome();
  document.body.innerHTML = '<img id="pic" src="https://example.com/a.jpg">';
  document.head.innerHTML = '<title>拖拽保存测试</title>';
});

afterEach(() => {
  uninstall?.();
  uninstall = null;
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe('拖拽保存出口收口', () => {
  it('成功出口：保留成功反馈并释放占位，可再次保存同一图片', async () => {
    await setup();
    const pic = document.getElementById('pic')!;
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('正在保存原图…');
    expect(dock()?.classList.contains('saving')).toBe(true);

    pending[0]!.resolve({ ok: true, outcome: 'saved' });
    await vi.waitFor(() => expect(dock()?.classList.contains('done')).toBe(true));
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('已存原图');
    expect(dock()?.classList.contains('saving')).toBe(false);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);
  });

  it('失败出口：显示错误并释放占位，不残留 saving', async () => {
    await setup();
    const pic = document.getElementById('pic')!;
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));

    pending[0]!.reject(new Error('The message port closed before a response was received.'));
    await vi.waitFor(() => expect(dock()?.classList.contains('error')).toBe(true));
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe(
      '与后台的连接中断，请稍后重试；若仍失败请刷新页面。',
    );
    expect(dock()?.classList.contains('saving')).toBe(false);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
  });

  it('sendMessage 永不 resolve：28s 硬超时退出保存态、显示超时错误、释放占位并自动淡出', async () => {
    await setup();
    const mod = await import('../src/content/dragSave');
    expect(mod.SAVE_REQUEST_TIMEOUT_MS).toBeGreaterThanOrEqual(25_000);
    expect(mod.SAVE_REQUEST_TIMEOUT_MS).toBeLessThanOrEqual(30_000);
    await Promise.resolve();
    vi.useFakeTimers();
    const pic = document.getElementById('pic')!;

    dropImage(pic);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent).toHaveLength(1);
    expect(pending).toHaveLength(1);
    expect(dock()?.classList.contains('saving')).toBe(true);
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('正在保存原图…');

    await vi.advanceTimersByTimeAsync(mod.SAVE_REQUEST_TIMEOUT_MS - 1);
    expect(dock()?.classList.contains('saving')).toBe(true);

    await vi.advanceTimersByTimeAsync(1);
    expect(dock()?.classList.contains('saving')).toBe(false);
    expect(dock()?.classList.contains('error')).toBe(true);
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toContain('超时');

    // 错误反馈自动淡出并移除空 Shadow host。
    await vi.advanceTimersByTimeAsync(4_200);
    await vi.advanceTimersByTimeAsync(200);
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // 占位已释放：同一张图可以重新发起保存。
    dropImage(pic);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);
  });

  it('保存中按 Esc：立即隐藏、阻止事件穿透输入框、释放占位，旧回包不覆盖新保存', async () => {
    await setup();
    document.body.innerHTML =
      '<img id="pic" src="https://example.com/a.jpg"><input id="field" />';
    const pic = document.getElementById('pic')!;
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));

    const field = document.getElementById('field') as HTMLInputElement;
    field.focus();
    const pageKeydown = vi.fn();
    field.addEventListener('keydown', pageKeydown);
    const escape = new KeyboardEvent('keydown', {
      key: 'Escape',
      bubbles: true,
      cancelable: true,
    });
    field.dispatchEvent(escape);
    expect(escape.defaultPrevented).toBe(true);
    expect(pageKeydown).not.toHaveBeenCalled();
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // 占位释放后可立即重试同一张图。
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);
    expect(dock()?.classList.contains('saving')).toBe(true);

    // 旧请求迟到成功：静默忽略，不覆盖第二次保存中的界面。
    pending[0]!.resolve({ ok: true, outcome: 'saved' });
    await flushTasks();
    expect(dock()?.classList.contains('saving')).toBe(true);
    expect(dock()?.classList.contains('done')).toBe(false);
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('正在保存原图…');

    // 旧请求 finally 不得删掉第二次同名保存的占位：期间 Alt+右键不得重复发送。
    altRightClick(pic);
    await Promise.resolve();
    expect(sent).toHaveLength(2);

    pending[1]!.resolve({ ok: true, outcome: 'saved' });
    await vi.waitFor(() => expect(dock()?.classList.contains('done')).toBe(true));
  });

  it('保存中点击关闭按钮 ×：立即隐藏、阻止点击穿透、释放占位，过期回包静默忽略', async () => {
    await setup();
    const pic = document.getElementById('pic')!;
    const pageClick = vi.fn();
    document.addEventListener('click', pageClick);
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));

    const close = shadow().querySelector<HTMLButtonElement>('.ff-dock-close');
    expect(close).not.toBeNull();
    expect(close!.getAttribute('aria-label')).toBe('关闭');
    const click = new MouseEvent('click', { bubbles: true, cancelable: true, composed: true });
    close!.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(pageClick).not.toHaveBeenCalled();
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    pending[0]!.resolve({ ok: true, outcome: 'saved' });
    await flushTasks();
    expect(dock()?.classList.contains('saving')).toBe(true);
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('正在保存原图…');

    pending[1]!.resolve({ ok: true, outcome: 'saved' });
    await vi.waitFor(() => expect(dock()?.classList.contains('done')).toBe(true));
  });

  it('新请求覆盖（saveSeq 变化）：清理旧 saving/占位，旧回包不覆盖新保存', async () => {
    await setup();
    document.body.innerHTML =
      '<img id="pic" src="https://example.com/a.jpg"><img id="pic2" src="https://example.com/b.jpg">';
    const pic = document.getElementById('pic')!;
    const pic2 = document.getElementById('pic2')!;
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));
    expect(dock()?.classList.contains('saving')).toBe(true);

    // 第一次仍在保存中，直接拖第二张图覆盖：旧请求占位立即释放，新保存进入 saving。
    dropImage(pic2);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    expect(sent.map((msg) => msg.url)).toEqual([
      'https://example.com/a.jpg',
      'https://example.com/b.jpg',
    ]);
    expect(dock()?.classList.contains('saving')).toBe(true);

    // 旧请求迟到成功不得覆盖新保存态。
    pending[0]!.resolve({ ok: true, outcome: 'saved' });
    await flushTasks();
    expect(dock()?.classList.contains('done')).toBe(false);
    expect(dock()?.classList.contains('saving')).toBe(true);
    expect(dock()?.querySelector('.ff-dock-title')?.textContent).toBe('正在保存原图…');

    // 新请求自己的占位仍在：重复 Alt+右键同一张新图不应重复发送。
    altRightClick(pic2);
    await Promise.resolve();
    expect(sent).toHaveLength(2);

    pending[1]!.resolve({ ok: true, outcome: 'saved' });
    await vi.waitFor(() => expect(dock()?.classList.contains('done')).toBe(true));
  });

  it('拖起新图覆盖旧保存后取消新拖拽：旧占位已释放，可立即重新保存原图', async () => {
    await setup();
    document.body.innerHTML =
      '<img id="pic" src="https://example.com/a.jpg"><img id="pic2" src="https://example.com/b.jpg">';
    const pic = document.getElementById('pic')!;
    const pic2 = document.getElementById('pic2')!;
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(1));

    // 起拖第二张图：onDragStart 取消旧保存界面并释放旧占位。
    pointerDown(pic2, 200, 300);
    pic2.dispatchEvent(
      dragEvent('dragstart', 220, 310, { dataTransfer: { setDragImage: vi.fn() } }),
    );
    const layout = layoutDropTarget(200, 300, window.innerWidth, window.innerHeight);
    document.dispatchEvent(dragEvent('drop', layout.left - 50, layout.top - 50));
    document.dispatchEvent(new Event('dragend', { bubbles: true }));
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // 旧占位已释放：同一张图能立即再次发送，而不是被判成「正在保存」。
    dropImage(pic);
    await vi.waitFor(() => expect(pending).toHaveLength(2));
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);

    pending[0]!.resolve({ ok: true, outcome: 'saved' });
    await flushTasks();
    expect(dock()?.classList.contains('saving')).toBe(true);
    expect(dock()?.classList.contains('done')).toBe(false);

    pending[1]!.resolve({ ok: true, outcome: 'saved' });
    await vi.waitFor(() => expect(dock()?.classList.contains('done')).toBe(true));
  });
});

describe('Alt+右键 toast 超时收尾', () => {
  it('请求永不 resolve 时 toast 超时转错误并自动消失，占位可释放后重试', async () => {
    await setup();
    const mod = await import('../src/content/dragSave');
    await Promise.resolve();
    vi.useFakeTimers();
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
      setTimeout(() => cb(0), 0);
      return 1;
    });
    const pic = document.getElementById('pic')!;

    altRightClick(pic);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent).toHaveLength(1);
    expect(shadow().querySelector('.ff-toast')?.textContent).toContain('正在获取高清原图');

    await vi.advanceTimersByTimeAsync(mod.SAVE_REQUEST_TIMEOUT_MS);
    const toast = shadow().querySelector<HTMLElement>('.ff-toast');
    expect(toast?.textContent).toContain('超时');
    expect(toast?.classList.contains('error')).toBe(true);

    // 错误提示自动收起并清理空 Shadow host。
    await vi.advanceTimersByTimeAsync(3_600);
    await vi.advanceTimersByTimeAsync(240);
    expect(document.getElementById('fullfold-content-root')).toBeNull();

    // 超时已释放占位：可再次发起同一张图的 Alt+右键保存。
    altRightClick(pic);
    await vi.advanceTimersByTimeAsync(0);
    expect(sent.filter((msg) => msg.type === MSG_SAVE_PAGE_IMAGE)).toHaveLength(2);
  });
});
