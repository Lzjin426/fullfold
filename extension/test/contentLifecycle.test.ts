// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_CONTENT_PING, MSG_FULLFOLD_CAPTURE } from '../src/lib/contentMessages';

interface FullfoldWindow extends Window {
  __FULLFOLD_CONTENT_LOADED__?: boolean;
  __FULLFOLD_CONTENT_LIVE__?: () => boolean;
  __FULLFOLD_CONTENT_TEARDOWN__?: () => void;
}

type MessageListener = (
  message: unknown,
  sender: chrome.runtime.MessageSender,
  sendResponse: (value: unknown) => void,
) => boolean | void;

const win = window as FullfoldWindow;
let runtimeId: string | undefined;
let messageListeners: Set<MessageListener>;
let storageListeners: Set<(...args: unknown[]) => void>;

beforeEach(() => {
  runtimeId = 'ext-live';
  messageListeners = new Set();
  storageListeners = new Set();
  vi.stubGlobal('chrome', {
    runtime: {
      get id() {
        return runtimeId;
      },
      getURL: (path: string) => path,
      onMessage: {
        addListener: (fn: MessageListener) => messageListeners.add(fn),
        removeListener: (fn: MessageListener) => messageListeners.delete(fn),
      },
      sendMessage: async () => undefined,
    },
    storage: {
      local: {
        get: async () => ({}),
        set: async () => undefined,
      },
      onChanged: {
        addListener: (fn: (...args: unknown[]) => void) => storageListeners.add(fn),
        removeListener: (fn: (...args: unknown[]) => void) => storageListeners.delete(fn),
      },
    },
  });
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(Date.now()), 0);
    return 1;
  });
  document.body.innerHTML = '';
});

afterEach(() => {
  try {
    win.__FULLFOLD_CONTENT_TEARDOWN__?.();
  } catch {
    // ignore
  }
  delete win.__FULLFOLD_CONTENT_LOADED__;
  delete win.__FULLFOLD_CONTENT_LIVE__;
  delete win.__FULLFOLD_CONTENT_TEARDOWN__;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.body.innerHTML = '';
  document.getElementById('fullfold-content-root')?.remove();
});

describe('内容脚本旧上下文接管与监听清理', () => {
  it('同一活上下文重复注入不叠加监听；旧上下文失效后先清理再安装', async () => {
    await import('../src/content/index');
    expect(messageListeners.size).toBe(1);
    expect(storageListeners.size).toBe(1);
    const oldListener = [...messageListeners][0]!;

    // 同一个仍有效的扩展上下文重复注入：直接跳过，不重复挂监听。
    vi.resetModules();
    await import('../src/content/index');
    expect(messageListeners.size).toBe(1);
    expect(storageListeners.size).toBe(1);
    expect(messageListeners.has(oldListener)).toBe(true);

    // 用旧监听真实打开一次区域截图遮罩，验证接管时旧遮罩/监听会被关闭。
    oldListener(
      { type: MSG_FULLFOLD_CAPTURE, mode: 'region' },
      {} as chrome.runtime.MessageSender,
      () => undefined,
    );
    const before = document.getElementById('fullfold-content-root');
    expect(before?.shadowRoot?.querySelector('.ff-shot-overlay')).not.toBeNull();

    // 扩展更新/重载：旧上下文失效（runtime.id 被收回），重新注入应执行旧清理。
    runtimeId = undefined;
    const removeSpy = vi.spyOn(window, 'removeEventListener');
    vi.resetModules();
    await import('../src/content/index');

    expect(messageListeners.size).toBe(1);
    expect(storageListeners.size).toBe(1);
    expect(messageListeners.has(oldListener)).toBe(false);
    expect(before?.isConnected).toBe(false);
    expect(document.getElementById('fullfold-content-root')).toBeNull();
    expect(removeSpy.mock.calls.some(([type]) => type === 'dragstart')).toBe(true);
    expect(removeSpy.mock.calls.some(([type]) => type === 'drop')).toBe(true);
    expect(removeSpy.mock.calls.some(([type]) => type === 'keydown')).toBe(true);

    // 新监听响应 ping 时带上当前文档令牌，供后台核对同文档。
    let response: unknown;
    for (const listener of messageListeners) {
      listener(
        { type: MSG_CONTENT_PING },
        {} as chrome.runtime.MessageSender,
        (value) => {
          response = value;
        },
      );
    }
    expect(response).toMatchObject({ ok: true, ready: true });
    expect(typeof (response as { token?: unknown }).token).toBe('string');
    expect((response as { token: string }).token.length).toBeGreaterThan(4);
  });
});
