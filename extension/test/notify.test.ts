// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  TOAST_HOST_ID,
  captureFailureNotice,
  captureSuccessNotice,
  noticeBadge,
  notifyCapture,
  offlineQueuedNotice,
  savingNotice,
  showInPageToast,
  unpairedNotice,
} from '../src/lib/notify';

interface FakeChrome {
  scripting?: {
    executeScript: ReturnType<typeof vi.fn>;
  };
  tabs?: {
    query: ReturnType<typeof vi.fn>;
  };
  notifications?: {
    create: ReturnType<typeof vi.fn>;
    clear?: ReturnType<typeof vi.fn>;
  };
  runtime?: {
    getURL: (path: string) => string;
  };
}

function installChrome(overrides: FakeChrome = {}): FakeChrome {
  const fake: FakeChrome = {
    scripting: { executeScript: vi.fn(async () => [{ result: undefined }]) },
    tabs: { query: vi.fn(async () => [{ id: 7, url: 'https://example.com/post' }]) },
    notifications: { create: vi.fn(async () => 'notification-id'), clear: vi.fn(async () => true) },
    runtime: { getURL: (path: string) => `chrome-extension://test/${path}` },
    ...overrides,
  };
  vi.stubGlobal('chrome', fake);
  return fake;
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.documentElement.innerHTML = '';
  document.body.innerHTML = '';
});

describe('页内悬浮轻提示', () => {
  it('注入 Shadow DOM，不污染原网页样式', () => {
    showInPageToast({ kind: 'warn', title: 'Fullfold 桌面端未打开', sub: '已暂存 2 条', sticky: true });

    const host = document.getElementById(TOAST_HOST_ID);
    expect(host).not.toBeNull();
    expect(host!.shadowRoot).not.toBeNull();
    expect(host!.style.position).toBe('fixed');
    expect(host!.shadowRoot!.querySelector('.ff-title')!.textContent).toBe('Fullfold 桌面端未打开');
    expect(host!.shadowRoot!.querySelector('.ff-sub')!.textContent).toBe('已暂存 2 条');
    const dot = host!.shadowRoot!.querySelector('.ff-dot')!;
    expect(dot.textContent).toBe('!');
    expect(dot.className).toBe('ff-dot warn');
    // 深色跟随系统，状态点使用桌面端深色 token
    const style = host!.shadowRoot!.querySelector('style')!.textContent ?? '';
    expect(style).toContain('prefers-color-scheme: dark');
    expect(style).toContain('--ff-warn:#FBBF24');
    expect(style).toContain('--ff-danger:#FF5A5F');
    expect(style).toContain('--ff-ok:#34D399');
    expect(style).toContain('--ff-accent:#409CFF');
    expect(style).toContain('.ff-dot.warn');
  });

  it('序列化注入自包含：脱离模块作用域执行不抛 ReferenceError', () => {
    const injected = new Function(
      'payload',
      `return (${showInPageToast.toString()})(payload);`,
    ) as (payload: Record<string, unknown>) => void;
    expect(() =>
      injected({ kind: 'ok', title: '已存入 Fullfold', sub: '新增 1 张图片', closeLabel: '关闭' }),
    ).not.toThrow();
    const host = document.getElementById(TOAST_HOST_ID)!;
    expect(host.shadowRoot!.querySelector('.ff-title')!.textContent).toBe('已存入 Fullfold');
    expect(host.shadowRoot!.querySelector('.ff-close')!.getAttribute('aria-label')).toBe('关闭');
  });

  it('同类更新原地替换，不会叠罗汉', () => {
    showInPageToast({ kind: 'info', title: '正在保存到 Fullfold…', sticky: true });
    showInPageToast({ kind: 'ok', title: '已存入 Fullfold', sub: '新增 1 张图片', sticky: true });

    const hosts = document.querySelectorAll(`#${TOAST_HOST_ID}`);
    expect(hosts).toHaveLength(1);
    expect(hosts[0]!.shadowRoot!.querySelector('.ff-title')!.textContent).toBe('已存入 Fullfold');
    expect(hosts[0]!.shadowRoot!.querySelector('.ff-dot')!.textContent).toBe('✓');
  });

  it('淡出动画期间复用宿主展示新提示，不会被旧定时器误删', async () => {
    showInPageToast({ kind: 'ok', title: '旧提示', sticky: true });
    const host = document.getElementById(TOAST_HOST_ID)!;
    const close = host.shadowRoot!.querySelector('.ff-close') as HTMLButtonElement;
    close.click();

    // 240ms 淡出删除定时器还没触发时，新的提示复用同一个宿主
    showInPageToast({ kind: 'warn', title: '新提示', sticky: true });
    await new Promise((resolve) => setTimeout(resolve, 320));

    expect(document.getElementById(TOAST_HOST_ID)).toBe(host);
    expect(host.shadowRoot!.querySelector('.ff-title')!.textContent).toBe('新提示');
    expect(host.shadowRoot!.querySelector('.ff-dot')!.className).toBe('ff-dot warn');
  });
});

describe('notifyCapture：页内 Toast 优先，系统通知兜底', () => {
  it('http 页面可注入时走页内 Toast，不重复发系统通知', async () => {
    const fake = installChrome();

    const result = await notifyCapture(offlineQueuedNotice(2));

    expect(result.mode).toBe('toast');
    expect(fake.scripting!.executeScript).toHaveBeenCalledTimes(1);
    const arg = fake.scripting!.executeScript.mock.calls[0]![0] as {
      target: { tabId: number };
      args: Array<Record<string, unknown>>;
    };
    expect(arg.target.tabId).toBe(7);
    expect(arg.args[0]).toMatchObject({
      kind: 'warn',
      title: 'Fullfold 桌面端未打开',
      sub: expect.stringContaining('2 条'),
    });
    expect(fake.notifications!.create).not.toHaveBeenCalled();
  });

  it('注入抛异常（扩展商店 / PDF 等）自动降级系统通知', async () => {
    const fake = installChrome({
      scripting: {
        executeScript: vi.fn(async () => {
          throw new Error('Cannot access contents of the page');
        }),
      },
    });

    const result = await notifyCapture(offlineQueuedNotice(1), { tabId: 9 });

    expect(result.mode).toBe('system');
    expect(fake.notifications!.create).toHaveBeenCalledTimes(1);
    const [id, options] = fake.notifications!.create.mock.calls[0]! as [string, Record<string, unknown>];
    expect(id).toBe('fullfold-capture-status');
    expect(options.iconUrl).toBe('chrome-extension://test/icons/128.png');
    expect(options.title).toBe('Fullfold 桌面端未打开');
    expect(String(options.message)).toContain('离线队列');
  });

  it('当前标签页不是 http/https（chrome://）时直接走系统通知', async () => {
    const fake = installChrome({
      tabs: { query: vi.fn(async () => [{ id: 3, url: 'chrome://extensions' }]) },
    });

    const result = await notifyCapture(captureFailureNotice('网页体积超过 16 MB 上限'));

    expect(result.mode).toBe('system');
    expect(fake.scripting!.executeScript).not.toHaveBeenCalled();
    expect(fake.notifications!.create).toHaveBeenCalledTimes(1);
  });

  it('系统通知也不可用时返回 none，但错误原因保留', async () => {
    const fake = installChrome({
      scripting: {
        executeScript: vi.fn(async () => {
          throw new Error('blocked');
        }),
      },
      notifications: {
        create: vi.fn(async () => {
          throw new Error('notifications disabled');
        }),
      },
    });
    expect(fake.notifications).toBeDefined();

    const result = await notifyCapture(savingNotice(), { tabId: 4 });
    expect(result.mode).toBe('none');
    expect(result.error).toContain('blocked');
  });

  it('页内注入永久悬空：3s 硬超时后降级系统通知，绝不永久卡住调用方', async () => {
    vi.useFakeTimers();
    const fake = installChrome({
      scripting: {
        executeScript: vi.fn(() => new Promise(() => undefined)),
      },
    });
    let resolved = false;
    const pending = notifyCapture(offlineQueuedNotice(1), { tabId: 9 }).then((result) => {
      resolved = true;
      return result;
    });
    await vi.advanceTimersByTimeAsync(2_999);
    expect(resolved).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    const result = await pending;
    expect(resolved).toBe(true);
    expect(result.mode).toBe('system');
    expect(result.error).toContain('timeout');
    expect(fake.notifications!.create).toHaveBeenCalledTimes(1);
  });
});

describe('保存状态文案与角标', () => {
  it('桌面端未运行 / 连接中断暂存离线队列时是警告态，绝不是绿色成功', () => {
    const notice = offlineQueuedNotice(3);
    expect(notice.kind).toBe('warn');
    expect(notice.sub).toContain('3 条');
    expect(notice.sub).toContain('自动同步');

    const badge = noticeBadge(notice.kind);
    expect(badge.text).not.toBe('✓');
    expect(badge.text).toBe('!');
    expect(badge.color).toBe('#D97706');
  });

  it('未配对 / 失败 / 成功分别使用警告、红色、绿色语义', () => {
    expect(unpairedNotice().kind).toBe('warn');
    expect(captureFailureNotice('原网页拒绝了图片访问').kind).toBe('err');
    expect(captureFailureNotice('原网页拒绝了图片访问').title).toBe('保存失败');
    expect(captureSuccessNotice('已保存文章', '新增 1').kind).toBe('ok');

    expect(noticeBadge('ok')).toEqual({ text: '✓', color: '#2E7D32' });
    expect(noticeBadge('err').color).toBe('#E5484D');
    expect(noticeBadge('info').text).toBe('…');
  });
});
