// @vitest-environment jsdom
/**
 * 后台页内一键剪藏消息回归：
 * - 校验来源标签页、站点/类型匹配、令牌格式与分站/总开关；
 * - 构造定向 selector 任务并交给统一保存管线，重复/排队/未知/失败映射正确；
 * - 不触发整页提取或系统弹窗（silentNotice）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MSG_INLINE_CAPTURE } from '../src/lib/contentMessages';
import {
  INLINE_SAVE_ENABLED_KEY,
  INLINE_SITE_ENABLED_KEYS,
} from '../src/lib/contentSettings';
import type { ArticleSaveTask, SaveFinish } from '../src/lib/saveTasks';
import { extractXArticleInBackground } from '../src/lib/tabExtract';

const mocks = vi.hoisted(() => ({ runSaveTask: vi.fn() }));

vi.mock('../src/lib/saveTasks', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../src/lib/saveTasks')>();
  return { ...actual, runSaveTask: mocks.runSaveTask };
});

type Listener = (
  msg: unknown,
  sender: chrome.runtime.MessageSender,
  sendResponse: (value: unknown) => void,
) => boolean | void;

let listener: Listener | null = null;
let store: Record<string, unknown> = {};

function noop(): void {
  // no-op
}

function installChrome(): void {
  const events = { addListener: noop, removeListener: noop };
  vi.stubGlobal('chrome', {
    contextMenus: {
      removeAll: (cb?: () => void) => cb?.(),
      create: noop,
      update: noop,
      onClicked: events,
    },
    commands: { onCommand: events },
    alarms: { onAlarm: events, create: noop, clear: async () => true },
    runtime: {
      id: 'test-extension',
      onInstalled: events,
      onStartup: events,
      onMessage: {
        addListener: (fn: Listener) => {
          listener = fn;
        },
      },
      sendMessage: async () => undefined,
      getURL: (path: string) => path,
      getManifest: () => ({ version: '0.2.12' }),
    },
    action: { setBadgeText: noop, setBadgeBackgroundColor: noop },
    notifications: { create: async () => 'n', clear: async () => true, onClicked: events },
    storage: {
      local: {
        get: async (keys: string | string[]) => {
          const list = Array.isArray(keys) ? keys : [keys];
          const out: Record<string, unknown> = {};
          for (const key of list) if (key in store) out[key] = store[key];
          return out;
        },
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string | string[]) => {
          for (const k of Array.isArray(key) ? key : [key]) delete store[k];
        },
      },
      onChanged: events,
    },
    tabs: { query: async () => [] },
    cookies: { getAll: async () => [] },
    scripting: { executeScript: async () => [] },
  });
  vi.stubGlobal('fetch', async () => new Response('', { status: 404 }));
}

async function boot(): Promise<Listener> {
  listener = null;
  vi.resetModules();
  await import('../src/background');
  if (!listener) throw new Error('background listener missing');
  return listener;
}

function send(
  fn: Listener,
  message: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): Promise<Record<string, unknown>> {
  return new Promise((resolve) => {
    const returned = fn(message, sender, (value) => resolve(value as Record<string, unknown>));
    expect(returned).toBe(true);
  });
}

const xSender = (): chrome.runtime.MessageSender =>
  ({
    tab: { id: 7, url: 'https://x.com/home', title: 'Home / X' },
  }) as chrome.runtime.MessageSender;

beforeEach(() => {
  store = {};
  mocks.runSaveTask.mockReset();
  installChrome();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

it('X 长文章在同窗后台打开指定原帖，加载失败清理后可重试且不跳转来源标签', async () => {
  const url = 'https://x.com/alice/status/222';
  const makeTab = vi.fn().mockResolvedValue({ id: 21 });
  const closeTab = vi.fn().mockResolvedValue(undefined);
  const getTab = vi.fn(async (id: number) =>
    id === 7 ? { windowId: 3 } : { status: 'complete', url },
  );
  const execute = vi.fn()
    .mockRejectedValueOnce(new Error('injection failed'))
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([{ result: { url, title: '独立标题', iconCandidates: [], extraction: { ok: true } } }]);
  Object.assign(chrome.tabs, { create: makeTab, remove: closeTab, get: getTab });
  Object.assign(chrome.scripting, { executeScript: execute });
  const source = 'https://x.com/home';
  const failed = await extractXArticleInBackground(7, source, url);
  expect(failed.extraction.ok).toBe(false);
  expect(closeTab).toHaveBeenCalledWith(21);
  const retried = await extractXArticleInBackground(7, source, url);
  expect(retried).toMatchObject({ url, title: '独立标题', extraction: { ok: true } });
  expect(makeTab.mock.calls).toEqual([
    [{ url, active: false, windowId: 3 }],
    [{ url, active: false, windowId: 3 }],
  ]);
  expect(closeTab).toHaveBeenCalledTimes(2);
  expect((await extractXArticleInBackground(7, source, 'https://example.com/alice/status/222')).extraction.ok).toBe(false);
  expect(makeTab).toHaveBeenCalledTimes(2);
});

describe('后台页内一键消息 handleInlineCaptureMessage', () => {
  it('参数校验：非网页/无标签页/站点或类型不匹配/令牌非法/开关关闭均拒绝且不跑保存', async () => {
    const fn = await boot();
    const base = {
      type: MSG_INLINE_CAPTURE,
      site: 'x',
      kind: 'x-tweet',
      token: 'ff-abc-1',
      pageUrl: 'https://x.com/home',
    };

    await expect(
      send(fn, base, {} as chrome.runtime.MessageSender),
    ).resolves.toMatchObject({ ok: false, outcome: 'failed' });
    await expect(
      send(fn, base, {
        tab: { id: 7, url: 'chrome://extensions', title: 'ext' },
      } as chrome.runtime.MessageSender),
    ).resolves.toMatchObject({ ok: false, outcome: 'failed' });
    await expect(
      send(fn, { ...base, site: 'unsplash', kind: 'unsplash-card' }, xSender()),
    ).resolves.toMatchObject({ ok: false, outcome: 'failed' });
    await expect(
      send(fn, { ...base, kind: 'unsplash-card' }, xSender()),
    ).resolves.toMatchObject({ ok: false, outcome: 'failed' });
    await expect(
      send(fn, { ...base, token: 'bad token"\']' }, xSender()),
    ).resolves.toMatchObject({ ok: false, outcome: 'failed' });
    expect(mocks.runSaveTask).not.toHaveBeenCalled();

    store[INLINE_SITE_ENABLED_KEYS.x] = false;
    await expect(send(fn, base, xSender())).resolves.toMatchObject({
      ok: false,
      outcome: 'failed',
      message: '页内一键按钮已关闭',
    });
    expect(mocks.runSaveTask).not.toHaveBeenCalled();

    store[INLINE_SITE_ENABLED_KEYS.x] = true;
    store[INLINE_SAVE_ENABLED_KEY] = false;
    await expect(send(fn, base, xSender())).resolves.toMatchObject({
      ok: false,
      outcome: 'failed',
    });
    expect(mocks.runSaveTask).not.toHaveBeenCalled();
  });

  it('合法请求构造 inline selector 与静默任务；重复映射 exists，保存/排队/未知/失败正确映射', async () => {
    const fn = await boot();
    const message = {
      type: MSG_INLINE_CAPTURE,
      site: 'x',
      kind: 'x-tweet',
      token: 'ff-abc-1',
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
    };

    mocks.runSaveTask.mockResolvedValueOnce({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'saved',
      title: '已保存推文',
      detail: '文章已存在',
      duplicate: true,
    } satisfies SaveFinish);
    const duplicate = await send(fn, message, xSender());
    expect(duplicate).toMatchObject({ ok: true, outcome: 'exists', title: '已保存推文' });
    expect(mocks.runSaveTask).toHaveBeenCalledTimes(1);
    const task = mocks.runSaveTask.mock.calls[0]?.[0] as ArticleSaveTask;
    expect(task).toMatchObject({
      kind: 'article',
      tabId: 7,
      pageUrl: 'https://x.com/home',
      pageTitle: 'Home / X',
      label: '已保存推文',
      silentNotice: true,
      expandThread: false,
      inline: {
        site: 'x',
        kind: 'x-tweet',
        selector: '[data-fullfold-inline-target="ff-abc-1"]',
      },
    });
    expect(task.taskId).toMatch(/^inline-/);

    mocks.runSaveTask.mockResolvedValueOnce({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'saved',
      title: '已保存推文',
      detail: '新增 1',
    } satisfies SaveFinish);
    await expect(send(fn, message, xSender())).resolves.toMatchObject({
      ok: true,
      outcome: 'saved',
      detail: '新增 1',
    });

    mocks.runSaveTask.mockResolvedValueOnce({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'queued',
      title: '已保存推文',
      detail: '已暂存',
    } satisfies SaveFinish);
    await expect(send(fn, message, xSender())).resolves.toMatchObject({
      ok: true,
      outcome: 'queued',
    });

    mocks.runSaveTask.mockResolvedValueOnce({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'unknown',
      title: '已保存推文',
      detail: '',
    } satisfies SaveFinish);
    await expect(send(fn, message, xSender())).resolves.toMatchObject({
      ok: false,
      outcome: 'unknown',
    });

    mocks.runSaveTask.mockResolvedValueOnce({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'failed',
      title: '没能提取这篇文章',
      detail: '内容已折叠，请点进原帖后一键收全',
    } satisfies SaveFinish);
    await expect(send(fn, message, xSender())).resolves.toMatchObject({
      ok: false,
      outcome: 'failed',
      detail: '内容已折叠，请点进原帖后一键收全',
    });

    mocks.runSaveTask.mockResolvedValueOnce(null);
    await expect(send(fn, message, xSender())).resolves.toMatchObject({
      ok: false,
      outcome: 'failed',
    });
  });

  it('各站各自只接受匹配的站点类型并生成相同定向任务', async () => {
    const fn = await boot();
    mocks.runSaveTask.mockResolvedValue({
      type: 'save-finish',
      taskId: 'inline',
      outcome: 'saved',
      title: '已保存',
      detail: '新增 1',
    } satisfies SaveFinish);

    const cases: Array<{
      url: string;
      site: string;
      kind: string;
      token: string;
    }> = [
      { url: 'https://unsplash.com/photos/a-ABC', site: 'unsplash', kind: 'unsplash-photo', token: 'ff-u-1' },
      { url: 'https://unsplash.com/s/photos/mountain', site: 'unsplash', kind: 'unsplash-card', token: 'ff-u-2' },
      { url: 'https://www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b', site: 'xiaohongshu', kind: 'xhs-note', token: 'ff-x-1' },
      { url: 'https://www.xiaohongshu.com/explore', site: 'xiaohongshu', kind: 'xhs-card', token: 'ff-x-2' },
      { url: 'https://github.com/alice/fullfold-demo', site: 'github', kind: 'github-repo', token: 'ff-g-1' },
      { url: 'https://github.com/alice/fullfold-demo/issues/42', site: 'github', kind: 'github-issue', token: 'ff-g-2' },
      { url: 'https://www.pinterest.com/pin/111/', site: 'pinterest', kind: 'pinterest-pin', token: 'ff-p-1' },
      { url: 'https://www.pinterest.com/alice/board/', site: 'pinterest', kind: 'pinterest-card', token: 'ff-p-2' },
      { url: 'https://www.bilibili.com/video/BV1Example0001', site: 'bilibili', kind: 'bili-video', token: 'ff-b-1' },
      { url: 'https://mp.weixin.qq.com/s/exampleArticleToken', site: 'wechat', kind: 'wechat-article', token: 'ff-w-1' },
      { url: 'https://zhuanlan.zhihu.com/p/654321', site: 'zhihu', kind: 'zhihu-article', token: 'ff-z-1' },
      { url: 'https://www.zhihu.com/question/123/answer/456', site: 'zhihu', kind: 'zhihu-article', token: 'ff-z-2' },
    ];
    for (const item of cases) {
      const reply = await send(
        fn,
        {
          type: MSG_INLINE_CAPTURE,
          site: item.site,
          kind: item.kind,
          token: item.token,
          pageUrl: item.url,
        },
        { tab: { id: 11, url: item.url, title: 'page' } } as chrome.runtime.MessageSender,
      );
      expect(reply).toMatchObject({ ok: true, outcome: 'saved' });
    }
    expect(mocks.runSaveTask).toHaveBeenCalledTimes(cases.length);
    const tasks = mocks.runSaveTask.mock.calls.map((call) => call[0] as ArticleSaveTask);
    expect(tasks.map((task) => task.inline?.kind)).toEqual(cases.map((item) => item.kind));
    expect(tasks.every((task) => task.inline?.selector.startsWith('[data-fullfold-inline-target="'))).toBe(true);
    // 图片素材站的页内收图进入图片任务（kind:images），绝不按文章提交。
    const imageKinds = new Set(['unsplash-photo', 'unsplash-card', 'pinterest-pin', 'pinterest-card']);
    tasks.forEach((task, index) => {
      expect(task.kind).toBe(imageKinds.has(cases[index]!.kind) ? 'images' : 'article');
    });
  });
});
