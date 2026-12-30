// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DEV_BRIDGE_PORTS, RELEASE_BRIDGE_PORTS } from '../src/lib/bridge';

const popupPath = ['popup.html', 'extension/popup.html']
  .map((p) => resolve(process.cwd(), p))
  .find((p) => existsSync(p));
if (!popupPath) throw new Error('找不到 popup.html，请在 extension/ 目录运行测试');
const popupHtml = readFileSync(popupPath, 'utf8');
const popupCss = readFileSync(resolve(popupPath, '../src/popup/popup.css'), 'utf8');

function popupBody(): string {
  const match = popupHtml.match(/<body>([\s\S]*?)<\/body>/);
  if (!match) throw new Error('popup.html 缺少 body');
  return match[1]!.replace(/<script[\s\S]*?<\/script>/g, '');
}

function pageImages(count: number) {
  return Array.from({ length: count }, (_, i) => ({
    url: `https://example.com/img-${i}.png`,
    alt: `图 ${i}`,
    caption: '',
    width: 1200,
    height: 800,
  }));
}

type PairPollResult = 'pending' | 'approved' | 'rejected' | 'expired';

interface Control {
  images: ReturnType<typeof pageImages>;
  siteImages?: ReturnType<typeof pageImages>;
  scanCalls: number;
  scanFails: number;
  captureCalls: number;
  captureStatus: number;
  healthCalls: number;
  healthOffline: boolean;
  healthDelay: number;
  /** /v1/health 返回的 edition 字段；不设置表示老桌面端（没有该字段）。 */
  healthEdition?: string;
  /** /v1/health 返回的 extension_version；不设置表示老桌面端（没有该字段）。 */
  healthExtensionVersion?: string;
  /** /v1/health 返回的 min_extension_version；不设置表示老桌面端（没有该字段）。 */
  healthMinExtensionVersion?: string;
  /** /v1/health 返回的 capabilities；不设置表示老桌面端（没有该字段）。 */
  healthCapabilities?: Record<string, unknown>;
  /** 插件清单版本；默认 0.2.7。 */
  manifestVersion?: string;
  /** 开发构建写入清单的 version_name；用户可见版本优先显示它。 */
  manifestVersionName?: string;
  /** /v1/pair（6 位码）返回的状态码；401 模拟配对码错误。 */
  pairStatus?: number;
  /** 是否预置已配对令牌，默认 true。 */
  hasToken?: boolean;
  /** 额外写入 storage 的键值（如双版本独立 token 测试）。 */
  storageSeed?: Record<string, unknown>;
  /** 自动配对创建请求的 HTTP 状态（404 模拟旧桌面端）。 */
  pairCreateStatus?: number;
  pairCreateError?: string;
  /** 自动配对轮询状态队列；每轮消费一个，最后一个保持不变。 */
  pairPoll?: PairPollResult[];
  pairToken?: string;
  pairRequestBodies?: Array<Record<string, unknown>>;
  pairRequestHeaders?: Array<Record<string, string>>;
  pairPolls?: number;
  /** 图片抓取（缩略图/本地化）返回的状态码；403 模拟防盗链拦截。 */
  imageStatus?: number;
  /** /v1/capture 依次返回的报告；队列耗尽后回退默认报告。 */
  captureReports?: unknown[];
  /** 轻量页面预览探测返回值（封面/作者/时长/站点名）。 */
  previewInfo?: Record<string, unknown> | null;
  pageUrl?: string;
  siteProbe?: Record<string, unknown> | null;
  siteExcerpt?: string | null;
  xTweetBody?: unknown;
  xTweetBodies?: Record<string, unknown>;
  articleInlineImages?: string[];
  videoInfo?: Record<string, unknown> | null;
  captureBodies?: Array<Record<string, unknown>>;
  sessionBodies?: Array<Record<string, unknown>>;
  disableAutoSession?: boolean;
  /** content script 消息记录（tabs.sendMessage）。 */
  contentMessages?: Array<{ tabId: number; message: Record<string, unknown> }>;
  /** 模拟桌面端尚未选择储存库（status.library 为空）。 */
  noLibrary?: boolean;
  /** 模拟 /v1/status 返回 500（桌面端内部错误）。 */
  statusError?: boolean;
  /** 模拟 /v1/status 返回 401（桌面端已吊销当前浏览器 token）。 */
  statusUnauthorized?: boolean;
  /** 记录 /v1/disconnect 收到的 token。 */
  disconnectTokens?: string[];
  /** 弹窗语言；默认中文。 */
  lang?: 'zh' | 'en';
  /** content script 对消息返回 undefined（无有效响应）。 */
  contentUndefined?: boolean;
  /** content script 发送消息抛错。 */
  contentError?: string;
  /** 补注入 content.js 的次数。 */
  injectCalls?: number;
}

const articleOutput = {
  url: 'https://example.com/post',
  title: '示例文章',
  extraction: {
    ok: true as const,
    article: {
      title: '示例文章',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: '摘要',
      markdown: '# 示例文章\n\n正文。',
      html: '<h1>示例文章</h1><p>正文。</p>',
      snapshotHtml: '<!doctype html><html><body><h1>示例文章</h1></body></html>',
      text: '示例文章 正文。',
      cover: null,
      inlineImages: [],
    },
  },
};

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

function tokenKeyForTest(edition: string | undefined): string {
  if (edition === 'release') return 'Fullfold.bridgeToken.release';
  if (edition === 'dev') return 'Fullfold.bridgeToken.dev';
  return 'Fullfold.bridgeToken';
}

function installChrome(control: Control): void {
  const messageListeners: Array<(msg: unknown) => void> = [];
  const store: Record<string, unknown> = {};
  if (control.hasToken !== false) {
    store[tokenKeyForTest(control.healthEdition)] = 'token-1';
  }
  if (control.disableAutoSession) store['Fullfold.videoAutoSession'] = false;
  if (control.storageSeed) Object.assign(store, control.storageSeed);
  const profile = {
    i18n: { getUILanguage: () => (control.lang === 'en' ? 'en-US' : 'zh-CN') },
    cookies: { getAll: async () => [{ name: 'session', value: 'example' }] },
    tabs: {
      query: async () => [
        {
          id: 1,
          url: control.pageUrl ?? 'https://example.com/post',
          title: '示例文章',
          favIconUrl: 'https://example.com/favicon.ico',
        },
      ],
      sendMessage: async (tabId: number, message: Record<string, unknown>) => {
        control.contentMessages?.push({ tabId, message });
        if (control.contentUndefined) return undefined;
        if (control.contentError) throw new Error(control.contentError);
        return { ok: true };
      },
    },
    storage: {
      local: {
        get: async (key: string | string[]) => {
          if (Array.isArray(key)) {
            const out: Record<string, unknown> = {};
            for (const k of key) if (k in store) out[k] = store[k];
            return out;
          }
          return { [key]: store[key] };
        },
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string | string[]) => {
          for (const k of Array.isArray(key) ? key : [key]) delete store[k];
        },
      },
    },
    runtime: {
      getURL: (path: string) => path,
      onMessage: {
        addListener: (fn: (msg: unknown) => void) => {
          messageListeners.push(fn);
        },
      },
      sendMessage: async (msg: { type?: string; task?: unknown }) => {
        if (msg.type === 'save-task' && msg.task) {
          const { runSaveTask } = await import('../src/lib/saveTasks');
          void runSaveTask(msg.task as never, {
            send: (message) => {
              for (const listener of messageListeners) listener(message);
            },
            announce: async () => undefined,
            afterQueue: async () => undefined,
            isCancelled: () => false,
          });
          return { ok: true };
        }
        if (msg.type === 'flush-offline') return { synced: 0, remaining: 0, failed: 0 };
        if (msg.type === 'open-item') return { ok: true };
        return { synced: 0, remaining: 0 };
      },
      getManifest: () => ({
        version: control.manifestVersion ?? '0.2.7',
        ...(control.manifestVersionName ? { version_name: control.manifestVersionName } : {}),
      }),
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        const source = String(opts.func ?? '');
        if (opts.files) {
          control.injectCalls = (control.injectCalls ?? 0) + 1;
          return [{ result: true }];
        }
        if (source.includes('probeSitePage')) {
          return [{ result: control.siteProbe ?? null }];
        }
        if (source.includes('collectCurrentPageImages')) {
          control.scanCalls += 1;
          if (control.scanFails > 0) {
            control.scanFails -= 1;
            throw new Error('Cannot access contents of the page');
          }
          return [
            {
              result: {
                pageUrl: control.pageUrl ?? 'https://example.com/post',
                pageTitle: '示例文章',
                ...(control.siteExcerpt ? { excerpt: control.siteExcerpt } : {}),
                images: control.siteImages ?? control.images,
              },
            },
          ];
        }
        if (source.includes('collectPageVideo')) {
          return [{ result: control.videoInfo ?? null }];
        }
        if (source.includes('collectPagePreview')) {
          return [{ result: control.previewInfo ?? null }];
        }
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('extractCurrentPage')) {
          const videos = control.videoInfo?.hasVideo
            ? [
                {
                  id: 'v1',
                  pageUrl: control.videoInfo.pageUrl,
                  ...(control.videoInfo.mediaUrl ? { mediaUrl: control.videoInfo.mediaUrl } : {}),
                  ...(control.videoInfo.poster ? { poster: control.videoInfo.poster } : {}),
                  platform: 'x',
                  ...(control.videoInfo.durationMs ? { durationMs: control.videoInfo.durationMs } : {}),
                },
              ]
            : [];
          if (!control.articleInlineImages) {
            return [
              {
                result: {
                  ...articleOutput,
                  extraction: {
                    ok: true as const,
                    article: { ...articleOutput.extraction.article, videos },
                  },
                },
              },
            ];
          }
          return [
            {
              result: {
                ...articleOutput,
                extraction: {
                  ok: true as const,
                  article: {
                    ...articleOutput.extraction.article,
                    inlineImages: control.articleInlineImages,
                    videos,
                  },
                },
              },
            },
          ];
        }
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: null }];
      },
    },
  };
  vi.stubGlobal('chrome', profile);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = (init?.method ?? 'GET').toUpperCase();
    if (url.includes('/v1/health')) {
      control.healthCalls += 1;
      if (control.healthDelay > 0) await sleep(control.healthDelay);
      if (control.healthOffline) throw new TypeError('Failed to fetch');
      return json({
        app: 'fullfold',
        protocol: 4,
        library: '灵感剪藏库',
        inbox: 2,
        ...(control.healthEdition ? { edition: control.healthEdition } : {}),
        ...(control.healthExtensionVersion
          ? { extension_version: control.healthExtensionVersion }
          : {}),
        ...(control.healthMinExtensionVersion
          ? { min_extension_version: control.healthMinExtensionVersion }
          : {}),
        ...(control.healthCapabilities ? { capabilities: control.healthCapabilities } : {}),
      });
    }
    if (url.includes('/v1/pair/request')) {
      const headers = (init?.headers ?? {}) as Record<string, string>;
      const pollMatch = /\/v1\/pair\/request\/([^/?#]+)/.exec(url);
      if (method === 'GET' && pollMatch) {
        control.pairPolls = (control.pairPolls ?? 0) + 1;
        const queue = control.pairPoll ?? ['pending'];
        const status = queue.length > 1 ? queue.shift()! : queue[0]!;
        if (status === 'approved') {
          return json({ status: 'approved', token: control.pairToken ?? 'token-auto' });
        }
        return json({ status });
      }
      if (method === 'POST') {
        const body = JSON.parse(String(init?.body ?? '{}'));
        control.pairRequestBodies?.push(body as Record<string, unknown>);
        control.pairRequestHeaders?.push(headers);
        if (control.pairCreateStatus && control.pairCreateStatus >= 400) {
          return json({ error: control.pairCreateError ?? 'bad_request' }, control.pairCreateStatus);
        }
        return json({ request_id: body.request_id, status: 'pending', expires_in: 60 }, 202);
      }
      return json({ error: 'not_found' }, 404);
    }
    if (url.includes('/v1/pair')) {
      if (control.pairStatus && control.pairStatus >= 400) {
        return json({ error: 'bad_code' }, control.pairStatus);
      }
      return json({ token: 'token-new' });
    }
    if (url.includes('/v1/disconnect')) {
      const headers = (init?.headers ?? {}) as Record<string, string>;
      const auth = headers.Authorization ?? headers.authorization ?? '';
      const token = /^Bearer\s+(.+)$/i.exec(auth)?.[1]?.trim() ?? '';
      control.disconnectTokens?.push(token);
      return new Response(null, { status: 204 });
    }
    if (url.includes('/v1/status')) {
      if (control.statusUnauthorized) return json({ error: 'bad_token' }, 401);
      if (control.statusError) return json({ error: 'server_error' }, 500);
      return json({
        library: control.noLibrary ? '' : '灵感剪藏库',
        inbox: 2,
        version: '0.2.0',
        folders: control.noLibrary ? [] : [{ id: 'inbox', name: '收件箱', parent: null }],
        tags: control.noLibrary ? [] : ['设计系统'],
      });
    }
    if (url.includes('syndication')) {
      const id = new URL(url).searchParams.get('id') ?? '';
      const body = control.xTweetBodies?.[id] ?? control.xTweetBody;
      if (body) return json(body);
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/video/session-cookies')) {
      control.sessionBodies?.push(JSON.parse(String(init?.body ?? '{}')));
      return json({ ok: true });
    }
    if (url.includes('/v1/capture/video')) {
      control.captureCalls += 1;
      const body = JSON.parse(String(init?.body ?? '{}'));
      control.captureBodies?.push(body as Record<string, unknown>);
      return json({ job_id: 'vjob-1', need_session: null });
    }
    if (url.includes('/v1/capture')) {
      control.captureCalls += 1;
      const body = JSON.parse(String(init?.body ?? '{}'));
      control.captureBodies?.push(body as Record<string, unknown>);
      if (control.captureStatus === 413) return json({ error: 'payload too large' }, 413);
      if (control.captureStatus === 426) return json({ error: 'extension_incompatible' }, 426);
      const queued = control.captureReports?.shift();
      if (queued) return json(queued);
      return json({ accepted: 1, duplicates: 0, failed: [], items: [] });
    }
    if (control.imageStatus && control.imageStatus >= 400) {
      return new Response('forbidden', { status: control.imageStatus });
    }
    return new Response(new Uint8Array([137, 80, 78, 71]), {
      status: 200,
      headers: { 'content-type': 'image/png' },
    });
  });
}

function newControl(overrides: Partial<Control> = {}): Control {
  return {
    images: pageImages(6),
    scanCalls: 0,
    scanFails: 0,
    captureCalls: 0,
    captureStatus: 200,
    healthCalls: 0,
    healthOffline: false,
    healthDelay: 0,
    pairStatus: 200,
    hasToken: true,
    xTweetBody: null,
    xTweetBodies: undefined,
    contentMessages: [],
    ...overrides,
  };
}

async function loadPopup(control: Control, expectedConn = 'ready'): Promise<void> {
  document.body.innerHTML = popupBody();
  document.body.className = '';
  installChrome(control);
  vi.resetModules();
  await import('../src/popup/main');
  await vi.waitFor(
    () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe(expectedConn),
    { timeout: 5000 },
  );
}

function buttonByText(text: string): HTMLButtonElement | undefined {
  return Array.from(document.querySelectorAll<HTMLButtonElement>('button')).find(
    (btn) => btn.textContent?.trim() === text,
  );
}

function click(id: string): void {
  const el = document.getElementById(id);
  if (!el) throw new Error(`missing #${id}`);
  el.click();
}

function pressEnter(init: KeyboardEventInit = {}): void {
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, ...init }));
}

async function readStorage(key: string): Promise<unknown> {
  const data = (await chrome.storage.local.get(key)) as Record<string, unknown>;
  return data[key];
}

beforeEach(() => {
  document.body.innerHTML = '';
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
  document.body.innerHTML = '';
});

describe('弹窗：中性 v9 单一弹窗', () => {
  it('345px 单一弹窗：品牌图标 + 连接状态 + 统一主按钮，同屏直达区域截图 / 挑选本页图片 / 拖拽开关', async () => {
    const control = newControl();
    await loadPopup(control);
    expect(popupHtml).not.toContain('ext-brand');
    expect(popupHtml).not.toContain('images-pane');
    expect(popupHtml).not.toContain('save-images-btn');
    expect(popupHtml).not.toContain('tab-images');
    expect(popupHtml).not.toContain('view-article');
    expect(popupHtml).not.toContain('view-images');
    expect(popupHtml).not.toContain('images-view');
    expect(popupHtml).not.toContain('picks-grid');
    expect(popupHtml).not.toContain('partial-view');
    expect(popupHtml).not.toContain('rescan-images');
    expect(popupHtml).not.toContain('page-card');
    expect(popupHtml).not.toContain('shot-viewport');
    expect(popupHtml).not.toContain('shot-fullpage');
    expect(popupHtml).not.toContain('整页长图');
    expect(popupHtml).not.toContain('可视区域');
    expect(popupHtml).not.toContain('不再盲存全页杂图');
    expect(popupHtml).not.toContain('更多选项');
    expect(popupHtml).not.toContain('已过滤小图标');
    expect(popupHtml).not.toContain('Alt+Shift+S');
    expect(popupCss).toMatch(/body\s*\{[^}]*width:\s*345px/s);
    expect(popupCss).toContain('--panel: #f6f6f7');
    expect(popupCss).toContain('--panel: #222326');
    const brandIcon = document.querySelector<HTMLImageElement>('.brand-icon');
    expect(brandIcon?.getAttribute('src')).toBe('icons/32.png');
    expect(document.querySelector('.brand-name')?.textContent).toBe('Fullfold');
    expect(document.querySelectorAll('[role="tab"]')).toHaveLength(0);
    // 已连接：绿色圆点 + 状态文字，图库名单独一行；悬停 title 看详情与版本。
    const dot = document.getElementById('bridge-badge');
    expect(dot?.classList.contains('ok')).toBe(true);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
    expect(document.getElementById('dest-name')?.textContent).toBe('灵感剪藏库');
    const title = document.getElementById('recheck-btn')?.getAttribute('title') ?? '';
    expect(title).toContain('已连接');
    expect(title).toContain('插件 v0.2.7');
    // 唯一主按钮 + 同屏次操作，无剩余底栏与快捷键碎字。
    expect(document.getElementById('save-article-btn')?.classList.contains('btn-main')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect(document.querySelectorAll('.btn-main')).toHaveLength(1);
    expect(document.getElementById('cta-kbd')).toBeNull();
    expect(document.querySelector('footer.foot')).toBeNull();
    expect(document.getElementById('shot-region')?.textContent).toContain('区域截图');
    expect(document.getElementById('open-gallery')?.textContent).toContain('挑选本页图片');
    expect(document.getElementById('command-list')?.getAttribute('role')).toBe('group');
    expect(document.getElementById('command-list')?.getAttribute('aria-label')).toBe('更多操作');
    // 同一屏直接露出：网页预览、文件夹与标签、主动作、区域截图、挑选本页图片、拖拽开关。
    for (const id of [
      'article-view',
      'dest-row',
      'fields-group',
      'save-article-btn',
      'command-list',
      'shot-region',
      'open-gallery',
      'drag-save-row',
    ]) {
      expect(document.getElementById(id)?.classList.contains('hidden'), id).toBe(false);
    }
    expect(document.getElementById('folder-select')?.closest('#fields-group')).not.toBeNull();
    expect(document.getElementById('folder-select')?.closest('#settings-drawer')).toBeNull();
    expect(document.getElementById('tags-input')?.closest('#fields-group')).not.toBeNull();
    // 拖拽存原图直露在主面板命令卡片第三行，抽屉不再重复。
    expect(document.getElementById('drag-save-toggle')?.closest('#command-list')).not.toBeNull();
    expect(document.getElementById('drag-save-toggle')?.closest('#settings-drawer')).toBeNull();
    expect(document.getElementById('drag-save-toggle')?.getAttribute('role')).toBe('switch');
    expect(document.getElementById('drag-save-toggle')?.getAttribute('aria-checked')).toBe('true');
    expect(document.getElementById('drag-save-toggle')?.getAttribute('aria-label')).toBe('拖拽存原图');
    expect(document.getElementById('settings-drawer')?.textContent).not.toContain('拖拽存原图');
    // 打开弹窗不自动扫描页面、不预下载图片，挑图只走点击后的页面内画廊。
    expect(control.scanCalls).toBe(0);
    expect(
      control.contentMessages?.some(
        (item) =>
          item.message.type === 'fullfold-open-gallery' || item.message.type === 'fullfold-start-capture',
      ),
    ).toBe(false);
    // 抽屉默认收起零打扰，点小齿轮展开/收起。
    const drawer = document.getElementById('settings-drawer')!;
    expect(drawer.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('settings-toggle')?.getAttribute('aria-controls')).toBe(
      'settings-drawer',
    );
    click('settings-toggle');
    expect(drawer.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('settings-toggle')?.getAttribute('aria-expanded')).toBe('true');
    click('settings-toggle');
    expect(drawer.classList.contains('hidden')).toBe(true);
  });

  it('点齿轮整页切入设置子视图，返回/齿轮/Esc 恢复主面板与滚动位置', async () => {
    const control = newControl();
    await loadPopup(control);
    const main = document.getElementById('main-content')!;
    const settings = document.getElementById('settings-drawer')!;
    const bottom = document.getElementById('bottom-bar')!;
    const extBody = document.getElementById('ext-body')!;
    const back = document.getElementById('settings-back-btn') as HTMLButtonElement;
    expect(back).not.toBeNull();
    expect(back.getAttribute('aria-label')).toBe('返回');
    expect(settings.querySelector('.settings-head')?.textContent).toContain('返回');
    expect(settings.querySelector('.settings-title')?.textContent).toBe('设置');
    expect(document.getElementById('settings-scroll')).not.toBeNull();
    expect(main.classList.contains('hidden')).toBe(false);
    expect(settings.classList.contains('hidden')).toBe(true);

    // 总开关、八站分站开关与「断开连接」都挂在设置子视图内，随整页切换可见。
    const inlineBlock = document.getElementById('inline-save-block')!;
    expect(settings.contains(inlineBlock)).toBe(true);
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
      'unpair-btn',
    ]) {
      expect(settings.contains(document.getElementById(id)), id).toBe(true);
    }
    // 「页内一键按钮」标题只保留一处，不再重复副标题。
    const inlineTitles = Array.from(
      inlineBlock.querySelectorAll('.drawer-caption, .opt-label'),
    ).filter((node) => node.textContent?.trim() === '页内一键按钮');
    expect(inlineTitles).toHaveLength(1);
    expect(inlineBlock.textContent?.match(/页内一键按钮/g) ?? []).toHaveLength(1);

    extBody.scrollTop = 180;
    click('settings-toggle');
    expect(main.classList.contains('hidden')).toBe(true);
    expect(bottom.classList.contains('hidden')).toBe(true);
    expect(settings.classList.contains('hidden')).toBe(false);
    expect(document.body.classList.contains('settings-mode')).toBe(true);
    expect(document.getElementById('settings-toggle')?.getAttribute('aria-expanded')).toBe('true');
    expect(document.activeElement).toBe(back);

    // 返回按钮：恢复主面板、底栏与滚动位置，焦点回到齿轮。
    click('settings-back-btn');
    expect(main.classList.contains('hidden')).toBe(false);
    expect(bottom.classList.contains('hidden')).toBe(false);
    expect(settings.classList.contains('hidden')).toBe(true);
    expect(document.body.classList.contains('settings-mode')).toBe(false);
    expect(extBody.scrollTop).toBe(180);
    expect(document.activeElement).toBe(document.getElementById('settings-toggle'));

    // 再点齿轮也能收起；Esc 只退设置子视图。
    click('settings-toggle');
    expect(settings.classList.contains('hidden')).toBe(false);
    click('settings-toggle');
    expect(settings.classList.contains('hidden')).toBe(true);
    click('settings-toggle');
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
    expect(settings.classList.contains('hidden')).toBe(true);
    expect(main.classList.contains('hidden')).toBe(false);
  });

  it('顶栏关闭按钮可收起弹窗，设置与关闭入口都有可读标签', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl();
    await loadPopup(control);
    expect(document.getElementById('settings-toggle')?.getAttribute('aria-label')).toBe('设置');
    expect(document.getElementById('close-popup-btn')?.getAttribute('aria-label')).toBe('关闭弹窗');
    expect(document.getElementById('recheck-btn')?.getAttribute('aria-label')).toContain('已连接');
    click('close-popup-btn');
    expect(closeSpy).toHaveBeenCalledTimes(1);
  });

  it('连接出错只保留一处提示，主按钮变成真实可用的「重新检测」并能恢复到可剪藏状态', async () => {
    const control = newControl({ statusError: true });
    await loadPopup(control, 'error');
    // 顶部一处错误提示，库名旁不再重复「连接异常」，也没有第二个重复重试按钮。
    const cards = document.querySelectorAll('.alert-card');
    expect(cards).toHaveLength(1);
    expect(cards[0]?.classList.contains('err')).toBe(true);
    expect(cards[0]?.textContent).toContain('连接 Fullfold 出错');
    expect(cards[0]?.textContent).toContain('请稍后重试');
    expect(document.querySelector('#banner-slot button')).toBeNull();
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('');
    expect(document.getElementById('recheck-btn')?.classList.contains('hidden')).toBe(true);
    // 主按钮不再是「剪藏当前网页」，而是真实可执行的恢复动作。
    const mainBtn = document.getElementById('save-article-btn') as HTMLButtonElement;
    expect(document.querySelectorAll('.btn-main')).toHaveLength(1);
    expect(mainBtn.classList.contains('recovery')).toBe(true);
    expect(mainBtn.disabled).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('重新检测');
    // 不可保存时隐藏文件夹/标签、挑图快选与拖拽开关；底栏的区域截图仍可用。
    expect(document.getElementById('fields-group')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('open-gallery')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('drag-save-row')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(true);
    const shot = document.getElementById('shot-region') as HTMLButtonElement;
    expect(shot.disabled).toBe(false);
    expect(document.getElementById('bottom-bar')?.classList.contains('hidden')).toBe(false);

    // 点击主按钮触发重新检测；桌面端恢复后回到可剪藏状态，没有派发保存任务。
    control.statusError = false;
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 4000 },
    );
    expect(control.captureCalls).toBe(0);
    expect(document.querySelector('.alert-card.err')).toBeNull();
    expect(document.getElementById('recheck-btn')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
    expect(mainBtn.classList.contains('recovery')).toBe(false);
    expect(mainBtn.disabled).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect(document.getElementById('fields-group')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('open-gallery')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('drag-save-row')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(false);
  });

  it('英文连接出错复用已有正确词条：说明内部错误稍后重试并提供 Recheck，不暗示逐张存图', async () => {
    const control = newControl({ statusError: true, lang: 'en' });
    await loadPopup(control, 'error');
    const card = document.querySelector('.alert-card.err');
    expect(card?.textContent).toContain('Error connecting to Fullfold');
    expect(card?.textContent).toContain('Fullfold internal error. Try again later.');
    expect(card?.textContent).not.toContain('save the images you need individually');
    expect(card?.textContent).not.toMatch(/[一-鿿]/);
    expect(document.getElementById('save-article-label')?.textContent).toBe('Recheck');
    expect(document.getElementById('recheck-btn')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('');
    expect(document.documentElement.lang).toBe('en');
  });

  it('普通离线（桌面端未运行）保持可暂存：保存进入离线队列，主按钮仍是剪藏当前网页', async () => {
    const control = newControl();
    await loadPopup(control);
    control.healthOffline = true;
    click('save-article-btn');
    await vi.waitFor(
      async () => {
        const queue = (await readStorage('Fullfold.offlineQueue')) as unknown[];
        expect(Array.isArray(queue) && queue.length).toBe(1);
      },
      { timeout: 6000 },
    );
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('not_running'),
      { timeout: 4000 },
    );
    expect(document.querySelector('.alert-card.warn')?.textContent).toContain('离线队列');
    expect(document.getElementById('recheck-btn')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('fields-group')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(false);
    expect(document.getElementById('offline-row')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('offline-label')?.textContent).toContain('1 条待同步');
  });

  it('常用标签一键点选会同步到标签框，再次点击取消，手动输入也同步高亮', async () => {
    const control = newControl({ healthEdition: 'release' });
    await loadPopup(control);
    const input = document.getElementById('tags-input') as HTMLInputElement;
    const chip = document.querySelector<HTMLButtonElement>('.chip[data-tag="设计系统"]');
    expect(chip).not.toBeNull();
    chip!.click();
    expect(input.value).toBe('设计系统');
    expect(chip!.classList.contains('on')).toBe(true);
    chip!.click();
    expect(input.value).toBe('');
    expect(chip!.classList.contains('on')).toBe(false);
    input.value = '设计系统 稍后读';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    expect(chip!.classList.contains('on')).toBe(true);
  });

  it('已连接时按 Enter 直接触发剪藏；输入法组合态不触发', async () => {
    const control = newControl();
    await loadPopup(control);
    pressEnter({ isComposing: true });
    await sleep(20);
    expect(control.captureCalls).toBe(0);
    pressEnter();
    await vi.waitFor(() => expect(control.captureCalls).toBeGreaterThanOrEqual(1), { timeout: 5000 });
  });

  it('设置抽屉页内一键按钮总开关与八站开关持久化并联动禁用态', async () => {
    const control = newControl();
    await loadPopup(control);
    click('settings-toggle');
    const master = document.getElementById('inline-save-toggle') as HTMLButtonElement;
    const x = document.getElementById('inline-save-x-toggle') as HTMLButtonElement;
    const unsplash = document.getElementById('inline-save-unsplash-toggle') as HTMLButtonElement;
    const xhs = document.getElementById('inline-save-xiaohongshu-toggle') as HTMLButtonElement;
    const github = document.getElementById('inline-save-github-toggle') as HTMLButtonElement;
    const pinterest = document.getElementById('inline-save-pinterest-toggle') as HTMLButtonElement;
    const bilibili = document.getElementById('inline-save-bilibili-toggle') as HTMLButtonElement;
    const wechat = document.getElementById('inline-save-wechat-toggle') as HTMLButtonElement;
    const zhihu = document.getElementById('inline-save-zhihu-toggle') as HTMLButtonElement;
    const sites = [x, unsplash, xhs, github, pinterest, bilibili, wechat, zhihu];
    expect(master.getAttribute('aria-checked')).toBe('true');
    expect(sites.every((btn) => btn.getAttribute('aria-checked') === 'true')).toBe(true);
    expect(sites.every((btn) => btn.disabled === false)).toBe(true);

    master.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.inlineSaveEnabled')).toBe(false);
    });
    expect(master.getAttribute('aria-checked')).toBe('false');
    expect(sites.every((btn) => btn.disabled === true)).toBe(true);
    // 总开关关闭时点击被禁用的分站按钮不会改写分站设置。
    x.click();
    expect(await readStorage('Fullfold.inlineSave.xEnabled')).toBeUndefined();

    master.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.inlineSaveEnabled')).toBe(true);
    });
    expect(sites.every((btn) => btn.disabled === false)).toBe(true);
    x.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.inlineSave.xEnabled')).toBe(false);
    });
    expect(x.getAttribute('aria-checked')).toBe('false');
    expect(unsplash.getAttribute('aria-checked')).toBe('true');
    expect(xhs.getAttribute('aria-checked')).toBe('true');
    zhihu.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.inlineSave.zhihuEnabled')).toBe(false);
    });
    expect(zhihu.getAttribute('aria-checked')).toBe('false');
    expect(github.getAttribute('aria-checked')).toBe('true');

    const reopened = newControl({
      storageSeed: {
        'Fullfold.inlineSaveEnabled': true,
        'Fullfold.inlineSave.unsplashEnabled': false,
        'Fullfold.inlineSave.zhihuEnabled': false,
        'Fullfold.inlineSave.githubEnabled': false,
      },
    });
    await loadPopup(reopened);
    click('settings-toggle');
    expect(
      (document.getElementById('inline-save-toggle') as HTMLButtonElement).getAttribute('aria-checked'),
    ).toBe('true');
    expect(
      (document.getElementById('inline-save-unsplash-toggle') as HTMLButtonElement).getAttribute(
        'aria-checked',
      ),
    ).toBe('false');
    expect(
      (document.getElementById('inline-save-x-toggle') as HTMLButtonElement).getAttribute('aria-checked'),
    ).toBe('true');
    expect(
      (document.getElementById('inline-save-zhihu-toggle') as HTMLButtonElement).getAttribute(
        'aria-checked',
      ),
    ).toBe('false');
    expect(
      (document.getElementById('inline-save-github-toggle') as HTMLButtonElement).getAttribute(
        'aria-checked',
      ),
    ).toBe('false');
    expect(
      (document.getElementById('inline-save-bilibili-toggle') as HTMLButtonElement).getAttribute(
        'aria-checked',
      ),
    ).toBe('true');
  });

  it('主面板的拖拽存原图开关会持久化到 chrome.storage.local', async () => {
    const control = newControl();
    await loadPopup(control);
    const toggle = document.getElementById('drag-save-toggle') as HTMLButtonElement;
    expect(toggle.classList.contains('on')).toBe(true);
    expect(toggle.getAttribute('aria-checked')).toBe('true');
    toggle.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.dragSaveEnabled')).toBe(false);
    });
    expect(toggle.classList.contains('on')).toBe(false);
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    toggle.click();
    await vi.waitFor(async () => {
      expect(await readStorage('Fullfold.dragSaveEnabled')).toBe(true);
    });
  });
});

describe('弹窗：网页截图入口', () => {
  it('仅保留区域截图：通知 content script 进入自由拉框并关闭弹窗，整页长图与可视区域入口已删除', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl();
    await loadPopup(control);
    expect(document.getElementById('shot-fullpage')).toBeNull();
    expect(document.getElementById('shot-viewport')).toBeNull();

    click('shot-region');
    await vi.waitFor(() =>
      expect(
        control.contentMessages?.some(
          (item) => item.message.type === 'fullfold-start-capture' && item.message.mode === 'region',
        ),
      ).toBe(true),
    );
    await vi.waitFor(() => expect(closeSpy).toHaveBeenCalled());
    expect(
      control.contentMessages?.some(
        (item) => item.message.mode === 'fullpage' || item.message.mode === 'viewport',
      ),
    ).toBe(false);
  });

  it('未配对时区域截图入口仍可用，可进入复制流程；保存入口依赖的挑图/拖拽项隐藏', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ hasToken: false });
    await loadPopup(control, 'unpaired');
    const shot = document.getElementById('shot-region') as HTMLButtonElement;
    expect(shot.disabled).toBe(false);
    expect(shot.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('open-gallery')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('drag-save-row')?.classList.contains('hidden')).toBe(true);
    click('shot-region');
    await vi.waitFor(() =>
      expect(
        control.contentMessages?.some(
          (item) => item.message.type === 'fullfold-start-capture' && item.message.mode === 'region',
        ),
      ).toBe(true),
    );
    await vi.waitFor(() => expect(closeSpy).toHaveBeenCalled());
  });

  it('未选库时区域截图入口仍可用，挑图保存入口仍禁用', async () => {
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ noLibrary: true });
    await loadPopup(control, 'no_library');
    const shot = document.getElementById('shot-region') as HTMLButtonElement;
    expect(shot.disabled).toBe(false);
    expect((document.getElementById('open-gallery') as HTMLButtonElement).disabled).toBe(true);
    click('shot-region');
    await vi.waitFor(() =>
      expect(control.contentMessages?.some((item) => item.message.type === 'fullfold-start-capture')).toBe(
        true,
      ),
    );
  });

  it('content script 返回 undefined 时提示重新发起，绝不当作成功关闭弹窗', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ contentUndefined: true });
    await loadPopup(control);
    click('shot-region');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 4000,
    });
    const text = document.querySelector('.alert-card.err')?.textContent ?? '';
    expect(text).toContain('截图没有完成');
    expect(text).toContain('重新打开插件');
    expect(closeSpy).not.toHaveBeenCalled();
    expect(control.injectCalls).toBeGreaterThanOrEqual(1);
  });

  it('消息口中断/权限失败给出对应的重新发起指引', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ contentError: 'Could not establish connection. Receiving end does not exist.' });
    await loadPopup(control);
    click('shot-region');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 4000,
    });
    const text = document.querySelector('.alert-card.err')?.textContent ?? '';
    expect(text).toContain('没有连上');
    expect(text).toContain('刷新页面');
    expect(text).not.toContain('插件刚更新');
    expect(closeSpy).not.toHaveBeenCalled();
  });
});

describe('弹窗：挑图内联快选入口', () => {
  it('点击挑图入口在弹窗内原地展开快选并扫描页面，查看全部再交给页面内画廊', async () => {
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ images: pageImages(6) });
    await loadPopup(control);
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(true);
    click('open-gallery');
    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(6),
      { timeout: 4000 },
    );
    expect(control.scanCalls).toBe(1);
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(false);
    expect(control.contentMessages?.some((item) => item.message.type === 'fullfold-open-gallery')).toBe(
      false,
    );
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 0 张图片');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(true);
    click('pick-all');
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 6 张图片');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 6 / 6');
    expect(buttonByText('保存 6 张图片')).toBeDefined();
    click('pick-clear');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 0 / 6');

    click('pick-view-all');
    await vi.waitFor(
      () =>
        expect(
          control.contentMessages?.some(
            (item) => item.message.type === 'fullfold-open-gallery',
          ),
        ).toBe(true),
      { timeout: 4000 },
    );
    const message = control.contentMessages?.find(
      (item) => item.message.type === 'fullfold-open-gallery',
    )?.message as { images?: unknown[]; pageUrl?: string } | undefined;
    expect(message?.images).toHaveLength(6);
    expect(message?.pageUrl).toBe('https://example.com/post');
    expect(control.scanCalls).toBe(1);
  });

  it('快选扫描失败可「立即重试」，重试成功后面板列出图片，查看全部仍打开画廊', async () => {
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ scanFails: 1 });
    await loadPopup(control);

    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 4000,
    });
    expect(document.querySelector('.alert-title')?.textContent).toBe('无法读取这个页面的图片');

    const retry = buttonByText('立即重试');
    expect(retry).toBeDefined();
    retry!.click();

    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(6),
      { timeout: 4000 },
    );
    expect(control.scanCalls).toBe(2);
    expect(document.querySelector('.alert-card.err')).toBeNull();
    click('pick-view-all');
    await vi.waitFor(
      () =>
        expect(
          control.contentMessages?.some(
            (item) => item.message.type === 'fullfold-open-gallery',
          ),
        ).toBe(true),
      { timeout: 4000 },
    );
  });

  it('文章保存失败时可「改存精选图片」，改为打开页面内挑图画廊', async () => {
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({ captureStatus: 413, images: pageImages(2) });
    await loadPopup(control);
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.err')).not.toBeNull(),
      { timeout: 5000 },
    );
    const fallback = buttonByText('改存精选图片');
    expect(fallback).toBeDefined();

    fallback!.click();
    await vi.waitFor(
      () =>
        expect(
          control.contentMessages?.some(
            (item) => item.message.type === 'fullfold-open-gallery',
          ),
        ).toBe(true),
      { timeout: 4000 },
    );
    expect(control.scanCalls).toBe(1);
    expect(document.querySelector('.alert-card.err')).toBeNull();
  });
});

describe('弹窗：保存结果语义', () => {
  it('文章候选图片超过单篇上限时，结果卡明确说明总数与已保存张数', async () => {
    const inline = Array.from(
      { length: 501 },
      (_, i) => `https://cdn.example.com/over-${i}.jpg`,
    );
    const control = newControl({ articleInlineImages: inline });
    await loadPopup(control);
    click('save-article-btn');
    await vi.waitFor(
      () => {
        const ok = document.querySelector('.alert-card.ok')?.textContent ?? '';
        expect(ok).toContain('本页共 501 张图片');
      },
      { timeout: 20000 },
    );
    const text = document.querySelector('.alert-card.ok')?.textContent ?? '';
    expect(text).toContain('超出单篇 500 张上限，已保存 500 张');
    expect(text).not.toContain('图片失败');
  });

  it('离线暂存时同样提示文章图片超限，且与下载失败区分', async () => {
    const inline = Array.from(
      { length: 501 },
      (_, i) => `https://cdn.example.com/queued-${i}.jpg`,
    );
    const control = newControl({ articleInlineImages: inline });
    await loadPopup(control);
    control.healthOffline = true;
    click('save-article-btn');
    await vi.waitFor(
      () => {
        const warn = document.querySelector('.alert-card.warn')?.textContent ?? '';
        expect(warn).toContain('本页共 501 张图片');
      },
      { timeout: 20000 },
    );
    const text = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(text).toContain('超出单篇 500 张上限，仅前 500 张进入待同步队列');
    expect(text).not.toContain('图片失败');
  });
});

describe('弹窗：重新检测竞态', () => {
  it('检测期间状态点保持禁用，重复点击不会并发探测', async () => {
    const control = newControl({ healthDelay: 120 });
    await loadPopup(control);

    const recheck = document.getElementById('recheck-btn') as HTMLButtonElement;
    control.healthCalls = 0;
    recheck.click();
    expect(recheck.disabled).toBe(true);
    recheck.click();
    await sleep(30);
    expect(recheck.disabled).toBe(true);

    await vi.waitFor(() => expect(recheck.disabled).toBe(false), { timeout: 4000 });
    expect(control.healthCalls).toBe(RELEASE_BRIDGE_PORTS.length + 1);
    expect(recheck.dataset.conn).toBe('ready');
  });

  it('开发版重新检测只探测开发端口段并完成一次确认', async () => {
    const control = newControl({ healthDelay: 120, manifestVersionName: '0.2.7-dev+cafe1234' });
    await loadPopup(control);
    const recheck = document.getElementById('recheck-btn') as HTMLButtonElement;
    control.healthCalls = 0;
    recheck.click();
    await vi.waitFor(() => expect(recheck.disabled).toBe(false), { timeout: 4000 });
    expect(control.healthCalls).toBe(DEV_BRIDGE_PORTS.length + 1);
    expect(recheck.dataset.conn).toBe('ready');
  });
});

describe('弹窗：显示连到的桌面端版本', () => {
  it('开发版桌面端悬停详情显示「Fullfold Dev（开发版）」', async () => {
    const control = newControl({ healthEdition: 'dev' });
    await loadPopup(control);
    expect(document.getElementById('recheck-btn')?.getAttribute('title')).toContain('Fullfold Dev（开发版）');
  });

  it('正式版桌面端悬停详情显示「Fullfold（正式版）」', async () => {
    const control = newControl({ healthEdition: 'release' });
    await loadPopup(control);
    expect(document.getElementById('recheck-btn')?.getAttribute('title')).toContain('Fullfold（正式版）');
  });

  it('老桌面端没有 edition 字段时只显示 Fullfold', async () => {
    const control = newControl();
    await loadPopup(control);
    const title = document.getElementById('recheck-btn')?.getAttribute('title') ?? '';
    expect(title).toContain('Fullfold');
    expect(title).not.toContain('正式版');
    expect(title).not.toContain('开发版');
  });

  it('未配对时自动匹配视图告诉用户已找到哪个版本', async () => {
    const control = newControl({ healthEdition: 'release', hasToken: false });
    await loadPopup(control, 'unpaired');
    expect(document.getElementById('pair-title')?.textContent).toBe('检测到运行中的 Fullfold（正式版）');
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('bottom-bar')?.classList.contains('hidden')).toBe(false);
    expect((document.getElementById('shot-region') as HTMLButtonElement).disabled).toBe(false);
    expect(document.getElementById('open-gallery')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('drag-save-row')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('请求连接桌面端');
  });

  it('连到正式版时配对码错误会提示「先退出正式版再试」', async () => {
    const control = newControl({ healthEdition: 'release', pairStatus: 401, hasToken: false });
    await loadPopup(control, 'unpaired');
    click('pair-link');
    expect(document.getElementById('pair-code-wrap')?.classList.contains('show')).toBe(true);
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '123456';
    click('pair-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), {
      timeout: 4000,
    });
    const text = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(text).toContain('现在连到的是正式版');
    expect(text).toContain('先退出正式版再试');
  });

  it('连到开发版时配对码错误会提示在开发版设置里重新生成', async () => {
    const control = newControl({ healthEdition: 'dev', pairStatus: 401, hasToken: false });
    await loadPopup(control, 'unpaired');
    click('pair-link');
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '123456';
    click('pair-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), {
      timeout: 4000,
    });
    expect(document.querySelector('.alert-card.warn')?.textContent).toContain('开发版设置');
  });
});

describe('弹窗：方案 A 自动匹配', () => {
  it('请求连接桌面端 → 轮询到允许 → 保存 dev 独立 token 并自动切回剪藏主界面', async () => {
    const control = newControl({
      healthEdition: 'dev',
      hasToken: false,
      pairPoll: ['pending', 'approved'],
      pairToken: 'dev-token-from-auto',
      pairRequestBodies: [],
      pairRequestHeaders: [],
    });
    await loadPopup(control, 'unpaired');
    expect(document.getElementById('pair-title')?.textContent).toBe('检测到运行中的 Fullfold Dev（开发版）');
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 5000 },
    );
    expect(control.pairRequestBodies).toHaveLength(1);
    const body = control.pairRequestBodies![0]!;
    expect(typeof body.request_id).toBe('string');
    expect(String(body.request_id).length).toBeGreaterThanOrEqual(8);
    expect(body.browser).toBeTruthy();
    expect(body.extension_version).toBe('0.2.7');
    expect(control.pairRequestHeaders![0]?.['X-Fullfold-Client']).toBe('extension');
    expect(control.pairPolls).toBeGreaterThanOrEqual(1);
    expect(await readStorage('Fullfold.bridgeToken.dev')).toBe('dev-token-from-auto');
    expect(await readStorage('Fullfold.bridgeToken.release')).toBeUndefined();
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('main-content')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
  });

  it('桌面端拒绝后明确提示并允许重新发送或改用 6 位配对码', async () => {
    const control = newControl({
      healthEdition: 'release',
      hasToken: false,
      pairPoll: ['rejected'],
    });
    await loadPopup(control, 'unpaired');
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.getElementById('pair-title')?.textContent).toBe('桌面端已拒绝连接'),
      { timeout: 4000 },
    );
    expect(document.getElementById('pair-status')?.textContent).toContain('拒绝');
    expect(document.getElementById('save-article-label')?.textContent).toBe('重新发送请求');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(false);
    click('pair-link');
    expect(document.getElementById('pair-code-wrap')?.classList.contains('show')).toBe(true);
    expect(await readStorage('Fullfold.bridgeToken.release')).toBeUndefined();
  });

  it('连接请求超时后提示重试或改用 6 位码', async () => {
    const control = newControl({
      healthEdition: 'release',
      hasToken: false,
      pairPoll: ['expired'],
    });
    await loadPopup(control, 'unpaired');
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.getElementById('pair-title')?.textContent).toBe('连接请求已超时'),
      { timeout: 4000 },
    );
    expect(document.getElementById('save-article-label')?.textContent).toBe('重新发送请求');
  });

  it('旧桌面端返回 404 时自动展开 6 位配对码兜底', async () => {
    const control = newControl({
      healthEdition: 'release',
      hasToken: false,
      pairCreateStatus: 404,
      pairCreateError: 'not_found',
    });
    await loadPopup(control, 'unpaired');
    click('save-article-btn');
    await vi.waitFor(
      () =>
        expect(document.getElementById('pair-status')?.textContent ?? '').toContain(
          '不支持自动连接',
        ),
      { timeout: 4000 },
    );
    expect(document.getElementById('pair-code-wrap')?.classList.contains('show')).toBe(true);
  });

  it('6 位配对码兜底按当前版本保存到各自独立槽位', async () => {
    const control = newControl({ healthEdition: 'dev', hasToken: false });
    await loadPopup(control, 'unpaired');
    click('pair-link');
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '654321';
    click('pair-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 4000 },
    );
    expect(await readStorage('Fullfold.bridgeToken.dev')).toBe('token-new');
    expect(await readStorage('Fullfold.bridgeToken.release')).toBeUndefined();
  });

  it('正式版与开发版 token 按 edition 独立存储，互不覆盖、互不串用', async () => {
    const control = newControl({
      healthEdition: 'dev',
      storageSeed: {
        'Fullfold.bridgeToken.release': 'release-token',
        'Fullfold.bridgeToken.dev': 'dev-token',
      },
    });
    await loadPopup(control, 'ready');
    expect(document.getElementById('recheck-btn')?.getAttribute('title')).toContain('Fullfold Dev（开发版）');
    // 切到正式版重新检测：读取正式版自己的槽位。
    control.healthEdition = 'release';
    click('recheck-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.getAttribute('title')).toContain('Fullfold（正式版）'),
      { timeout: 4000 },
    );
    expect(await readStorage('Fullfold.bridgeToken.release')).toBe('release-token');
    expect(await readStorage('Fullfold.bridgeToken.dev')).toBe('dev-token');

    // 只有正式版 token 时连开发版：绝不借用正式版 token，而是回到自动匹配。
    document.body.innerHTML = '';
    const onlyRelease = newControl({
      healthEdition: 'dev',
      hasToken: false,
      storageSeed: { 'Fullfold.bridgeToken.release': 'release-token' },
    });
    await loadPopup(onlyRelease, 'unpaired');
    expect(document.getElementById('pair-title')?.textContent).toContain('Fullfold Dev（开发版）');
  });
});

describe('弹窗：三站点主动适配', () => {
  it.each([
    ['unsplash', 'photo', 'https://unsplash.com/photos/aaAbbbCCCCC', 'https://images.unsplash.com/photo-1'],
    ['pinterest', 'pin', 'https://www.pinterest.com/pin/123/', 'https://i.pinimg.com/originals/a/b/c/photo.jpg'],
  ] as const)('%s 单图主按钮只提交图片', async (siteId, pageKind, pageUrl, imageUrl) => {
    const control = newControl({
      pageUrl, images: [{ ...pageImages(1)[0], url: imageUrl }], captureBodies: [],
      siteProbe: { siteId, pageKind, siteLabel: siteId, description: '', badgeText: siteId },
    });
    await loadPopup(control);
    expect(document.getElementById('save-article-label')?.textContent).toBe('收原图');
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureBodies?.[0]?.kind).toBe('images'), { timeout: 5000 });
    expect(control.captureCalls).toBe(1);
  });

  it('详情单图保存与挑图画廊消息都携带站点摘要 excerpt', async () => {
    const detail = newControl({
      pageUrl: 'https://unsplash.com/photos/canal-MR5PWA0d8Ic',
      images: [{ ...pageImages(1)[0], url: 'https://images.unsplash.com/photo-1' }],
      captureBodies: [],
      siteExcerpt: 'Evening canal',
      siteProbe: { siteId: 'unsplash', pageKind: 'photo', siteLabel: 'unsplash', description: '', badgeText: 'unsplash' },
    });
    await loadPopup(detail);
    click('save-article-btn');
    await vi.waitFor(() => expect(detail.captureBodies?.[0]?.kind).toBe('images'), { timeout: 5000 });
    expect((detail.captureBodies?.[0]?.source as Record<string, unknown>).excerpt).toBe('Evening canal');

    document.body.innerHTML = '';
    const listImages = pageImages(2).map((image, index) => ({
      ...image,
      url: `https://images.unsplash.com/photo-list-${index}`,
    }));
    const list = newControl({
      pageUrl: 'https://unsplash.com/s/photos/canal',
      images: listImages,
      captureBodies: [],
      siteExcerpt: 'List description',
      siteProbe: { siteId: 'unsplash', pageKind: 'gallery', siteLabel: 'unsplash', description: '', badgeText: 'unsplash' },
    });
    await loadPopup(list);
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    click('open-gallery');
    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(2),
      { timeout: 4000 },
    );
    click('pick-view-all');
    await vi.waitFor(
      () => expect(list.contentMessages?.some((item) => item.message.type === 'fullfold-open-gallery')).toBe(true),
      { timeout: 4000 },
    );
    const openMsg = list.contentMessages?.find((item) => item.message.type === 'fullfold-open-gallery')?.message;
    expect(openMsg?.excerpt).toBe('List description');
  });

  it('列表快选保存携带站点摘要 excerpt', async () => {
    const listImages = pageImages(2).map((image, index) => ({
      ...image,
      url: `https://images.unsplash.com/photo-list-${index}`,
    }));
    const control = newControl({
      pageUrl: 'https://unsplash.com/s/photos/canal',
      images: listImages,
      captureBodies: [],
      siteExcerpt: 'List description',
      siteProbe: { siteId: 'unsplash', pageKind: 'gallery', siteLabel: 'unsplash', description: '', badgeText: 'unsplash' },
    });
    await loadPopup(control);
    click('open-gallery');
    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(2),
      { timeout: 4000 },
    );
    document.querySelector<HTMLButtonElement>('#pick-grid .pick-item')!.click();
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 6000 });
    const body = control.captureBodies?.[0] as { source?: Record<string, unknown> };
    expect(body.source?.excerpt).toBe('List description');
  });

  it('详情没有原图时不提交文章或图片', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/photos/abc', images: [],
      siteProbe: { siteId: 'unsplash', pageKind: 'photo', siteLabel: 'Unsplash', description: '', badgeText: 'Unsplash' },
    });
    await loadPopup(control);
    click('save-article-btn');
    await vi.waitFor(() => expect(document.body.textContent).toContain('无法确认当前作品的原图'));
    expect(control.captureCalls).toBe(0);
  });

  it('首页主按钮只进入挑图，不自动保存', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/', images: pageImages(2),
      siteProbe: { siteId: 'unsplash', pageKind: 'gallery', siteLabel: 'Unsplash', description: '', badgeText: 'Unsplash' },
    });
    await loadPopup(control);
    expect(document.getElementById('save-article-label')?.textContent).toBe('挑选本页图片');
    click('save-article-btn');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(2));
    expect(control.captureCalls).toBe(0);
  });

  it('Unsplash 照片页自动切「页面图片」并显示识别徽章', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/photos/abc',
      images: pageImages(1),
      siteProbe: {
        siteId: 'unsplash',
        siteLabel: 'Unsplash',
        pageKind: 'photo',
        badgeText: '已识别：Unsplash 照片',
        description: '已换取无裁切高清原图，保留摄影师与原页链接。',
        preferredTab: 'images',
        imageCountHint: 1,
      },
    });
    await loadPopup(control);
    expect(document.getElementById('site-badge')).toBeNull();
    expect(document.getElementById('gallery-hint')).toBeNull();
    expect(control.scanCalls).toBe(0);
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    click('open-gallery');
    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(1),
      { timeout: 4000 },
    );
    expect(control.scanCalls).toBe(1);
    (document.getElementById('tags-input') as HTMLInputElement).value = '旅行,建筑';
    click('pick-view-all');
    await vi.waitFor(
      () => expect(control.contentMessages?.some((item) => item.message.type === 'fullfold-open-gallery')).toBe(true),
      { timeout: 4000 },
    );
    expect(control.contentMessages?.find((entry) => entry.message.type === 'fullfold-open-gallery')?.message.options)
      .toEqual({ tags: ['旅行', '建筑'] });
    expect(control.scanCalls).toBe(1);
  });

  it('X 长串页展示极简单行「自动展开长串」开关并持久化 xAutoExpandThread', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/100',
      siteProbe: {
        siteId: 'x',
        siteLabel: 'X',
        pageKind: 'thread',
        badgeText: '已识别：X 连续长串',
        description: '自动展开长帖并补全长串，保存为标准 Markdown 与高清配图。',
        preferredTab: 'article',
        toggle: {
          prefKey: 'xAutoExpandThread',
          defaultValue: true,
          label: '自动展开长串（最多 30 条）',
          hint: '剪藏时顺手轻滚到底（上限 30 条）',
        },
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    click('settings-toggle');
    expect(document.getElementById('site-toggle-row')?.closest('#settings-drawer')).not.toBeNull();
    expect(document.getElementById('site-toggle-label')?.textContent).toBe('自动展开长串（最多 30 条）');
    expect(document.getElementById('site-toggle-label')?.getAttribute('title')).toContain('上限 30 条');
    expect(document.getElementById('site-badge')).toBeNull();
    click('site-toggle');
    await vi.waitFor(async () => {
      const stored = (await chrome.storage.local.get('xAutoExpandThread')) as Record<string, unknown>;
      expect(stored.xAutoExpandThread).toBe(false);
    });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存文章');
    expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(false);
  });

  it('小红书切「页面图片」走站点精准收图，仅列全套轮播图', async () => {
    const control = newControl({
      pageUrl: 'https://www.xiaohongshu.com/explore/64f1a2b3c4d5e6f708091a2b',
      images: pageImages(6),
      siteImages: pageImages(2),
      siteProbe: {
        siteId: 'xiaohongshu',
        siteLabel: '小红书',
        pageKind: 'note',
        badgeText: '已识别：小红书图文笔记',
        description: '正文、话题与全套无水印轮播图一起保存。',
        preferredTab: 'article',
        imageCountHint: 2,
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('save-article-label')?.textContent).toBe('保存小红书笔记'), { timeout: 4000 });
    expect(document.getElementById('site-badge')).toBeNull();
    vi.spyOn(window, 'close').mockImplementation(() => undefined);
    click('open-gallery');
    await vi.waitFor(
      () => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(2),
      { timeout: 4000 },
    );
    click('pick-view-all');
    await vi.waitFor(
      () => expect(control.contentMessages?.some((item) => item.message.type === 'fullfold-open-gallery')).toBe(true),
      { timeout: 4000 },
    );
    const message = control.contentMessages?.find(
      (item) => item.message.type === 'fullfold-open-gallery',
    )?.message as { images?: unknown[] } | undefined;
    expect(message?.images).toHaveLength(2);
    await vi.waitFor(
      () => expect((document.getElementById('open-gallery') as HTMLButtonElement).disabled).toBe(false),
      { timeout: 4000 },
    );
    click('open-gallery');
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存小红书笔记');
  });
});

describe('弹窗：轻量文章站', () => {
  it('少数派 / 掘金 / CSDN 识别徽章与保存按钮各用自己的文案', async () => {
    const cases = [
      {
        pageUrl: 'https://sspai.com/post/123456',
        siteId: 'sspai',
        siteLabel: '少数派',
        badge: '已识别：少数派文章',
        badgeText: '少数派文章',
        label: '保存少数派文章',
      },
      {
        pageUrl: 'https://juejin.cn/post/7123456789012345678',
        siteId: 'juejin',
        siteLabel: '掘金',
        badge: '已识别：掘金文章',
        badgeText: '掘金文章',
        label: '保存掘金文章',
      },
      {
        pageUrl: 'https://blog.csdn.net/alice/article/details/123456789',
        siteId: 'csdn',
        siteLabel: 'CSDN',
        badge: '已识别：CSDN文章',
        badgeText: 'CSDN文章',
        label: '保存 CSDN 文章',
      },
    ];
    for (const item of cases) {
      const control = newControl({
        pageUrl: item.pageUrl,
        siteProbe: {
          siteId: item.siteId,
          siteLabel: item.siteLabel,
          pageKind: 'article',
          badgeText: item.badge,
          description: '保存干净正文、原图与离线原排版快照。',
          preferredTab: 'article',
          imageCountHint: 2,
        },
      });
      await loadPopup(control);
      await vi.waitFor(
        () => expect(document.getElementById('save-article-label')?.textContent).toBe(item.label),
        { timeout: 4000 },
      );
      expect(document.getElementById('site-badge')).toBeNull();
    }
  });
});

describe('弹窗：配对入口优先级', () => {
  it('浏览器内置页未配对时仍优先显示自动匹配配对入口', async () => {
    const control = newControl({ pageUrl: 'chrome://extensions', hasToken: false });
    await loadPopup(control, 'unpaired');
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(true);
    const status = document.getElementById('pair-status')?.textContent ?? '';
    expect(status).toContain('配对');
  });
});

describe('弹窗：网页附带视频', () => {
  it('抽屉内展示视频登录态开关，保存网页时正文与视频一起发送并默认转交登录态', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/12',
      videoInfo: {
        hasVideo: true, durationMs: 12000,
        mediaUrl: 'https://video.twimg.com/amplify_video/1.mp4',
        poster: 'https://pbs.twimg.com/poster.jpg',
        pageUrl: 'https://x.com/alice/status/12', pageTitle: 'X 视频',
      },
      captureBodies: [],
      sessionBodies: [],
    });
    await loadPopup(control);
    expect(document.querySelectorAll('[role="tab"]')).toHaveLength(0);
    expect(document.getElementById('tab-video')).toBeNull();
    expect(document.getElementById('video-hint')).toBeNull();
    click('settings-toggle');
    expect(document.getElementById('video-session-setting')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('video-session-setting')?.closest('#settings-drawer')).not.toBeNull();
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 5000 });
    const body = control.captureBodies?.[0] as any;
    expect(body.kind).toBe('article');
    expect(body.article.markdown).toContain('正文');
    expect(body.video.platform).toBe('x');
    expect(body.video.duration_ms).toBe(12000);
    await vi.waitFor(() => expect(control.sessionBodies).toHaveLength(1), { timeout: 5000 });
    expect(control.sessionBodies?.[0]?.platform).toBe('x');
  });

  it('关闭开关后仍可剪藏，但不会递交登录状态', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/12', disableAutoSession: true, sessionBodies: [],
      videoInfo: { hasVideo: true, durationMs: null, mediaUrl: null, poster: null, pageUrl: 'https://x.com/alice/status/12', pageTitle: '视频' },
    });
    await loadPopup(control);
    expect((document.getElementById('video-session-enabled') as HTMLInputElement).checked).toBe(false);
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 5000 });
    await vi.waitFor(() => expect(document.querySelector('.alert-card.ok')).not.toBeNull(), { timeout: 5000 });
    expect(control.sessionBodies).toHaveLength(0);
  });
});

describe('弹窗：用户可见版本', () => {
  it('清单带 version_name 时悬停标题显示开发版本，数字版本仍用于比较', async () => {
    const control = newControl({
      healthExtensionVersion: '0.2.7',
      manifestVersionName: '0.2.7-dev+gabc1234.dirty',
    });
    await loadPopup(control);
    const title = document.getElementById('recheck-btn')?.getAttribute('title') ?? '';
    expect(title).toContain('插件 v0.2.7-dev+gabc1234.dirty');
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件版本过旧');
  });
});

describe('弹窗：插件版本提醒（不阻塞 / 不兼容 / 收到新版后清除）', () => {
  it('兼容但落后随附版本：轻提示且仍可剪藏，重试不改结果，收到新版才消失', async () => {
    const control = newControl({
      healthExtensionVersion: '0.2.14',
      healthMinExtensionVersion: '0.2.7',
      manifestVersion: '0.2.13',
    });
    await loadPopup(control);
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '插件可更新至 v0.2.14',
        ),
      { timeout: 4000 },
    );
    const text = document.getElementById('banner-slot')?.textContent ?? '';
    expect(text).toContain('当前 v0.2.13，仍可正常剪藏。');
    expect(text).not.toContain('暂时无法剪藏');
    expect(document.querySelector('#banner-slot .alert-close')).toBeNull();
    // 兼容提醒不阻塞主操作：仍能正常发起剪藏。
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(false);
    // 展开更新步骤：商店与手动安装分开说明。
    const toggle = buttonByText('查看更新');
    expect(toggle).toBeDefined();
    toggle!.click();
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '如果通过商店安装，请在浏览器扩展管理页检查更新。',
        ),
      { timeout: 2000 },
    );
    const expanded = document.getElementById('banner-slot')?.textContent ?? '';
    expect(expanded).toContain('如果手动安装，请下载并解压新版离线包，替换原目录后重新加载。');
    expect(expanded).toContain('只有收到新的版本信息后，更新提醒才会消失。');
    // 重新检测但版本未变（更新未生效）：提醒继续保留，不伪造成功。
    const calls = control.healthCalls;
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(calls), { timeout: 4000 });
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 4000 },
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
      '插件可更新至 v0.2.14',
    );
    // 收到新版（清单版本达到随附版本）后，提醒自动消失。
    const finalCalls = control.healthCalls;
    control.manifestVersion = '0.2.14';
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(finalCalls), {
      timeout: 4000,
    });
    await vi.waitFor(
      () => {
        expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready');
        expect((document.getElementById('recheck-btn') as HTMLButtonElement).disabled).toBe(false);
      },
      { timeout: 4000 },
    );
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain(
          '插件可更新至',
        ),
      { timeout: 4000 },
    );
  });

  it('低于最低兼容版本：开关说明、展开步骤、暂停剪藏且不提供关闭；重试仍保留', async () => {
    const control = newControl({
      healthExtensionVersion: '0.2.14',
      healthMinExtensionVersion: '0.2.7',
      manifestVersion: '0.2.6',
    });
    await loadPopup(control);
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '插件版本过旧，需更新至 v0.2.7 或以上',
        ),
      { timeout: 4000 },
    );
    const text = document.getElementById('banner-slot')?.textContent ?? '';
    expect(text).toContain('当前 v0.2.6。更新前暂时无法剪藏网页、图片和视频；原配对仍有效，无需断开连接。');
    expect(document.querySelector('#banner-slot .alert-close')).toBeNull();
    // 连接状态与版本提醒独立：仍显示已连接，但剪藏入口改为更新插件。
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
    expect(document.getElementById('save-article-label')?.textContent).toBe('更新浏览器插件');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(false);
    expect((document.getElementById('shot-region') as HTMLButtonElement).disabled).toBe(true);
    expect((document.getElementById('open-gallery') as HTMLButtonElement).disabled).toBe(true);
    expect((document.getElementById('settings-toggle') as HTMLButtonElement).disabled).toBe(false);
    // 点主按钮只展开更新步骤，不发起剪藏。
    click('save-article-btn');
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '如果通过商店安装，请在浏览器扩展管理页检查更新。',
        ),
      { timeout: 2000 },
    );
    expect(control.captureCalls).toBe(0);
    const expanded = document.getElementById('banner-slot')?.textContent ?? '';
    expect(expanded).toContain('当前 v0.2.6 / 最低兼容 v0.2.7');
    expect(expanded).toContain('如果手动安装，请下载并解压新版离线包，替换原目录后重新加载。');
    expect(expanded).toContain('原来的配对仍然有效，无需断开连接');
    // 重新检测仍是不兼容旧版：提醒保留。
    const calls = control.healthCalls;
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(calls), { timeout: 4000 });
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 4000 },
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
      '插件版本过旧，需更新至 v0.2.7 或以上',
    );
    // 升级到兼容线后从「不兼容」降为「可更新」，剪藏恢复可用。
    const upgradeCalls = control.healthCalls;
    control.manifestVersion = '0.2.7';
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(upgradeCalls), {
      timeout: 4000,
    });
    await vi.waitFor(
      () => {
        expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready');
        expect((document.getElementById('recheck-btn') as HTMLButtonElement).disabled).toBe(false);
      },
      { timeout: 4000 },
    );
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '插件可更新至 v0.2.14',
        ),
      { timeout: 4000 },
    );
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect((document.getElementById('shot-region') as HTMLButtonElement).disabled).toBe(false);
  });

  it('相同 / 更新版本、老桌面端缺少兼容线或读不到清单版本时不误报', async () => {
    await loadPopup(
      newControl({
        healthExtensionVersion: '0.2.14',
        healthMinExtensionVersion: '0.2.7',
        manifestVersion: '0.2.14',
      }),
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件可更新至');
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件版本过旧');

    document.body.innerHTML = '';
    await loadPopup(
      newControl({
        healthExtensionVersion: '0.2.14',
        healthMinExtensionVersion: '0.2.7',
        manifestVersion: '0.2.15',
      }),
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件可更新至');

    // 老桌面端只带 extension_version、不带 min_extension_version：无法确认兼容线，不提示。
    document.body.innerHTML = '';
    await loadPopup(
      newControl({
        healthExtensionVersion: '0.2.14',
        manifestVersion: '0.2.13',
      }),
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件可更新至');

    document.body.innerHTML = '';
    await loadPopup(newControl());
    expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain('插件可更新至');
  });
});

describe('弹窗：桌面端过旧与配对码兜底', () => {
  it('自动连接 404：明确桌面端过旧并保留配对码入口；手动配对后提示更新桌面端，能力恢复后清除', async () => {
    const control = newControl({
      healthEdition: 'release',
      healthExtensionVersion: '0.2.14',
      healthMinExtensionVersion: '0.2.7',
      manifestVersion: '0.2.14',
      hasToken: false,
      pairCreateStatus: 404,
      pairCreateError: 'not_found',
    });
    await loadPopup(control, 'unpaired');
    click('save-article-btn');
    await vi.waitFor(
      () =>
        expect(document.getElementById('pair-status')?.textContent ?? '').toContain(
          '不支持自动连接',
        ),
      { timeout: 4000 },
    );
    expect(document.getElementById('pair-title')?.textContent).toBe('桌面端过旧，暂不支持自动连接');
    expect(document.getElementById('pair-code-wrap')?.classList.contains('show')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('使用配对码连接');
    expect(await readStorage('Fullfold.desktopNoAutoPair.release')).toBe(true);
    const requestsBefore = control.pairRequestBodies?.length ?? 0;
    click('save-article-btn');
    await sleep(30);
    expect(control.pairRequestBodies?.length ?? 0).toBe(requestsBefore);

    // 通过 6 位配对码连接旧桌面端：连接可用，同时保留更新桌面端的轻提醒。
    const input = document.getElementById('pair-code') as HTMLInputElement;
    input.value = '654321';
    click('pair-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 5000 },
    );
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
          '桌面端可更新',
        ),
      { timeout: 4000 },
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').toContain(
      '已通过配对码连接',
    );
    // 旧桌面端能力位仍缺失：重新检测不清除提醒。
    const calls = control.healthCalls;
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(calls), { timeout: 4000 });
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready'),
      { timeout: 4000 },
    );
    expect(document.getElementById('banner-slot')?.textContent ?? '').toContain('桌面端可更新');
    // 桌面端更新后暴露 auto_pair 能力位：提醒与本地标记一起清除。
    const capCalls = control.healthCalls;
    control.healthCapabilities = { auto_pair: true };
    click('recheck-btn');
    await vi.waitFor(() => expect(control.healthCalls).toBeGreaterThan(capCalls), {
      timeout: 4000,
    });
    await vi.waitFor(
      () => {
        expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('ready');
        expect((document.getElementById('recheck-btn') as HTMLButtonElement).disabled).toBe(false);
      },
      { timeout: 4000 },
    );
    await vi.waitFor(
      () =>
        expect(document.getElementById('banner-slot')?.textContent ?? '').not.toContain(
          '桌面端可更新',
        ),
      { timeout: 4000 },
    );
    expect(await readStorage('Fullfold.desktopNoAutoPair.release')).toBeUndefined();
  });

  it('开发版与正式版的桌面端能力提醒分开记录', async () => {
    const control = newControl({
      healthEdition: 'dev',
      manifestVersionName: '0.2.14-dev+cafe1234',
      hasToken: false,
      pairCreateStatus: 404,
      pairCreateError: 'not_found',
    });
    await loadPopup(control, 'unpaired');
    click('save-article-btn');
    await vi.waitFor(
      () =>
        expect(document.getElementById('pair-status')?.textContent ?? '').toContain(
          '不支持自动连接',
        ),
      { timeout: 4000 },
    );
    expect(await readStorage('Fullfold.desktopNoAutoPair.dev')).toBe(true);
    expect(await readStorage('Fullfold.desktopNoAutoPair.release')).toBeUndefined();
  });
});

describe('弹窗：页面真实预览与快选（v9 39/40/43）', () => {
  it('展示真实封面、作者与时长；封面加载失败回退通用占位，字段缺失只显示真实可得项', async () => {
    const control = newControl({
      previewInfo: {
        coverUrl: 'https://cdn.example.com/cover.jpg',
        author: '林间',
        durationMs: 120000,
        siteName: '光影手记',
      },
    });
    await loadPopup(control);
    await vi.waitFor(
      () => expect(document.getElementById('page-meta')?.textContent).toBe('光影手记 · 林间 · 2 分钟'),
      { timeout: 4000 },
    );
    const img = document.getElementById('page-cover-img') as HTMLImageElement;
    expect(img.getAttribute('src')).toBe('https://cdn.example.com/cover.jpg');
    expect(document.getElementById('page-title')?.textContent).toBe('示例文章');
    expect(document.getElementById('article-view')?.classList.contains('has-cover')).toBe(false);
    img.dispatchEvent(new Event('load'));
    expect(document.getElementById('article-view')?.classList.contains('has-cover')).toBe(true);
    // 加载失败回退到通用占位图标与已有标题，不留下破图。
    img.dispatchEvent(new Event('error'));
    expect(document.getElementById('article-view')?.classList.contains('has-cover')).toBe(false);

    document.body.innerHTML = '';
    const plain = newControl();
    await loadPopup(plain);
    expect(document.getElementById('article-view')?.classList.contains('has-cover')).toBe(false);
    expect(document.getElementById('page-cover-img')?.getAttribute('src')).toBeNull();
    expect(document.getElementById('page-meta')?.textContent).toBe('example.com');
    expect(plain.scanCalls).toBe(0);
  });

  it('视频页复用已探测封面与时长，不编造额外信息', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/alice/status/12',
      videoInfo: {
        hasVideo: true,
        durationMs: 45000,
        mediaUrl: 'https://video.twimg.com/amplify_video/1.mp4',
        poster: 'https://pbs.twimg.com/poster.jpg',
        pageUrl: 'https://x.com/alice/status/12',
        pageTitle: 'X 视频',
      },
    });
    await loadPopup(control);
    await vi.waitFor(
      () => expect(document.getElementById('page-meta')?.textContent).toBe('x.com · 45 秒'),
      { timeout: 4000 },
    );
    expect(document.getElementById('page-cover-img')?.getAttribute('src')).toBe(
      'https://pbs.twimg.com/poster.jpg',
    );
  });

  it('内联快选：首次展开才扫描、过滤垃圾图、最多 9 张，选择/全选/反选/清空与底部按钮切换', async () => {
    const images = [
      ...pageImages(12),
      { url: 'https://example.com/icon.png', alt: 'icon', caption: '', width: 32, height: 32 },
    ];
    const control = newControl({ images });
    await loadPopup(control);
    expect(control.scanCalls).toBe(0);
    const main = document.getElementById('save-article-btn') as HTMLButtonElement;
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');

    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(9), {
      timeout: 4000,
    });
    expect(control.scanCalls).toBe(1);
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 0 / 9');
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 0 张图片');
    expect(main.disabled).toBe(true);
    expect(document.getElementById('pick-clear')?.hasAttribute('disabled')).toBe(true);
    expect(document.getElementById('app')?.classList.contains('pick-mode')).toBe(true);
    expect((document.getElementById('pick-collapse') as HTMLButtonElement).disabled).toBe(false);

    const items = () => Array.from(document.querySelectorAll<HTMLButtonElement>('#pick-grid .pick-item'));
    expect(items().map((item) => item.dataset.url)).toEqual(pageImages(9).map((img) => img.url));
    items()[0]!.click();
    expect(items()[0]!.classList.contains('selected')).toBe(true);
    expect(items()[0]!.getAttribute('aria-pressed')).toBe('true');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 1 / 9');
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 1 张图片');
    expect(main.disabled).toBe(false);

    click('pick-all');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 9 / 9');
    expect(items().every((item) => item.classList.contains('selected'))).toBe(true);
    click('pick-invert');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 0 / 9');
    expect(main.disabled).toBe(true);

    items()[1]!.click();
    items()[2]!.click();
    click('pick-invert');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 7 / 9');
    click('pick-clear');
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 0 / 9');
    expect(items().every((item) => !item.classList.contains('selected'))).toBe(true);

    items()[0]!.click();
    click('pick-collapse');
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('app')?.classList.contains('pick-mode')).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect(document.getElementById('open-gallery')?.getAttribute('aria-expanded')).toBe('false');
    click('open-gallery');
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('app')?.classList.contains('pick-mode')).toBe(true);
    expect(document.getElementById('pick-count')?.textContent).toBe('已选 1 / 9');
    expect(items()[0]!.classList.contains('selected')).toBe(true);
    expect(control.scanCalls).toBe(1);
  });

  it('内联快选保存只发送勾选图片并走现有后台图片任务，成功后清空并收起', async () => {
    const control = newControl({
      captureBodies: [],
      captureReports: [{ accepted: 2, duplicates: 0, failed: [], items: ['id-0', 'id-1'] }],
    });
    await loadPopup(control);
    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(6), {
      timeout: 4000,
    });
    const items = Array.from(document.querySelectorAll<HTMLButtonElement>('#pick-grid .pick-item'));
    items[0]!.click();
    items[2]!.click();
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 2 张图片');
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 6000 });
    const body = control.captureBodies?.[0] as { kind?: string; images?: Array<{ url: string }> };
    expect(body?.kind).toBe('images');
    expect(body?.images?.map((image) => image.url)).toEqual([
      'https://example.com/img-0.png',
      'https://example.com/img-2.png',
    ]);
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.ok')?.textContent ?? '').toContain('已写入 Fullfold'),
      { timeout: 6000 },
    );
    expect(document.querySelector('.alert-card.ok')?.textContent).toContain('已保存 2 张图片');
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(false);
  });

  it('重复图片结果不显示无效的更新标签/强制重抓动作，并明确显示重复数量', async () => {
    const control = newControl({
      captureBodies: [],
      captureReports: [{ accepted: 0, duplicates: 1, failed: [], items: [] }],
    });
    await loadPopup(control);
    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(6), {
      timeout: 4000,
    });
    document.querySelector<HTMLButtonElement>('#pick-grid .pick-item')!.click();
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 6000 });
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.info')?.textContent ?? '').toContain('重复 1'),
      { timeout: 6000 },
    );
    const card = document.querySelector('.alert-card.info')!;
    expect(card.textContent).toContain('这些图片已经在库里');
    expect(card.textContent).not.toContain('更新标签/文件夹');
    expect(card.textContent).not.toContain('强制重新抓取');
    const labels = Array.from(card.querySelectorAll('button')).map((btn) => btn.textContent?.trim());
    expect(labels).not.toContain('更新标签/文件夹');
    expect(labels).not.toContain('强制重新抓取');
  });

  it('部分保存失败按 43 稿展示真实计数、库名与失败条目；重试只重发失败项', async () => {
    const images = pageImages(3).map((image, index) =>
      index === 2 ? { ...image, alt: '' } : image,
    );
    const control = newControl({
      images,
      captureBodies: [],
      captureReports: [
        {
          accepted: 2,
          duplicates: 0,
          failed: [{ url: images[2]!.url, reason: 'http_404' }],
          items: ['id-0', 'id-1'],
        },
        { accepted: 1, duplicates: 0, failed: [], items: ['id-2'] },
      ],
    });
    await loadPopup(control);
    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(3), {
      timeout: 4000,
    });
    click('pick-all');
    click('save-article-btn');
    await vi.waitFor(() => expect(document.querySelector('.partial-result')).not.toBeNull(), {
      timeout: 6000,
    });
    const card = document.querySelector('.partial-result')!;
    expect(card.querySelector('.partial-title')?.textContent).toBe('还有 1 张没保存');
    expect(card.querySelector('.partial-desc')?.textContent).toBe(
      '2 张已存入「灵感剪藏库」。请保留网页，重试剩下这张。',
    );
    const rows = Array.from(card.querySelectorAll('.partial-item'));
    expect(rows).toHaveLength(1);
    expect(rows[0]?.textContent).toContain('img-2.png · 图片地址无效或已失效');
    const thumb = rows[0]?.querySelector<HTMLImageElement>('.partial-thumb img');
    expect(thumb?.getAttribute('src')).toBe(images[2]!.url);
    expect(card.querySelector('.partial-later')?.textContent).toBe('稍后');
    const retryBtn = card.querySelector<HTMLButtonElement>('.partial-retry');
    expect(retryBtn?.textContent).toBe('重试 1 张');
    expect(card.querySelector('.alert-close')).toBeNull();

    retryBtn!.click();
    await vi.waitFor(() => expect(control.captureCalls).toBe(2), { timeout: 6000 });
    const retried = control.captureBodies?.[1] as { images?: Array<{ url: string }> };
    expect(retried?.images?.map((image) => image.url)).toEqual([images[2]!.url]);
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.ok')?.textContent ?? '').toContain('已写入 Fullfold'),
      { timeout: 6000 },
    );
    expect(document.querySelector('.partial-result')).toBeNull();
    expect(document.getElementById('quick-pick-panel')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
  });

  it('无法逐项映射时保留已保存/未保存语义并禁用重试，不提供全量重提', async () => {
    const closeSpy = vi.spyOn(window, 'close').mockImplementation(() => undefined);
    const control = newControl({
      images: pageImages(3),
      captureBodies: [],
      captureReports: [{ accepted: 2, duplicates: 0, failed: [], items: ['id-0', 'id-1'] }],
    });
    await loadPopup(control);
    click('open-gallery');
    await vi.waitFor(() => expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(3), {
      timeout: 4000,
    });
    click('pick-all');
    click('save-article-btn');
    await vi.waitFor(() => expect(document.querySelector('.partial-result')).not.toBeNull(), {
      timeout: 6000,
    });
    const card = document.querySelector('.partial-result')!;
    expect(card.querySelector('.partial-title')?.textContent).toBe('还有 1 张没保存');
    expect(card.querySelector('.partial-desc')?.textContent).toContain('已保存 2 张，未保存 1 张');
    expect(card.querySelector('.partial-desc')?.textContent).toContain('稍后重新选择未保存的图片');
    expect(card.querySelectorAll('.partial-item')).toHaveLength(0);
    expect(card.querySelector('.partial-retry')).toBeNull();
    expect(card.querySelector('.partial-later')).not.toBeNull();
    expect(control.captureCalls).toBe(1);
    click('pick-view-all');
    await vi.waitFor(
      () => expect(control.contentMessages?.some((item) => item.message.type === 'fullfold-open-gallery')).toBe(true),
      { timeout: 4000 },
    );
    expect(control.captureCalls).toBe(1);
    await vi.waitFor(() => expect(closeSpy).toHaveBeenCalled());
  });

  it('快选无图片、未选库与不支持页按真实能力空态或禁用', async () => {
    const empty = newControl({ images: [] });
    await loadPopup(empty);
    click('open-gallery');
    await vi.waitFor(() => expect(document.getElementById('pick-empty')?.textContent).toBe('没有找到可保存的图片'), {
      timeout: 4000,
    });
    expect(document.querySelectorAll('#pick-grid .pick-item')).toHaveLength(0);
    expect(document.getElementById('pick-view-all')?.classList.contains('hidden')).toBe(true);
    expect((document.getElementById('pick-all') as HTMLButtonElement).disabled).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存 0 张图片');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(true);

    document.body.innerHTML = '';
    const noLib = newControl({ noLibrary: true });
    await loadPopup(noLib, 'no_library');
    const pick = document.getElementById('open-gallery') as HTMLButtonElement;
    expect(pick.disabled).toBe(true);
    pick.click();
    await sleep(30);
    expect(noLib.scanCalls).toBe(0);
    expect(document.getElementById('save-article-label')?.textContent).toBe('剪藏当前网页');
    expect((document.getElementById('save-article-btn') as HTMLButtonElement).disabled).toBe(true);
    expect((document.getElementById('shot-region') as HTMLButtonElement).disabled).toBe(false);

    document.body.innerHTML = '';
    const unpaired = newControl({ hasToken: false });
    await loadPopup(unpaired, 'unpaired');
    expect(document.getElementById('open-gallery')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('command-list')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('bottom-bar')?.classList.contains('hidden')).toBe(false);
    expect(unpaired.scanCalls).toBe(0);

    document.body.innerHTML = '';
    const unsupported = newControl({ pageUrl: 'chrome://extensions' });
    await loadPopup(unsupported, 'unsupported');
    expect(document.body.classList.contains('unsupported-page')).toBe(true);
    expect(document.getElementById('bottom-bar')?.classList.contains('hidden')).toBe(true);
  });
});

describe('弹窗：按浏览器断开连接与弹窗边缘', () => {
  it('已连接时在设置抽屉提供「断开连接」：二次确认说明范围，确认后仅清本浏览器 token 并恢复未配对', async () => {
    const control = newControl({
      healthEdition: 'release',
      disconnectTokens: [],
      storageSeed: {
        'Fullfold.bridgeToken.dev': 'dev-token-preserved',
        'Fullfold.dragSaveEnabled': false,
        'Fullfold.offlineQueue': [
          {
            id: 'q_keep',
            at: 1,
            label: '保留的离线记录',
            payload: { kind: 'images', source: { url: 'https://example.com/a', title: 'a' }, images: [] },
          },
        ],
        'Fullfold.lastResult': { at: 1, ok: true, message: '保留结果' },
      },
    });
    await loadPopup(control, 'ready');
    click('settings-toggle');
    const unpair = document.getElementById('unpair-btn') as HTMLButtonElement;
    expect(unpair.classList.contains('hidden')).toBe(false);
    expect(unpair.textContent).toContain('断开连接');

    // 第一次点击只打开二次确认，不立即清 token。
    unpair.click();
    const layer = document.getElementById('disconnect-confirm')!;
    expect(layer.classList.contains('hidden')).toBe(false);
    expect(layer.textContent).toContain('断开当前浏览器的连接？');
    expect(layer.textContent).toContain('仅断开当前浏览器与 Fullfold 的配对');
    expect(layer.textContent).toContain('不影响历史剪藏');
    expect(layer.textContent).toContain('可随时重新配对');
    expect(await readStorage('Fullfold.bridgeToken.release')).toBe('token-1');
    expect(control.disconnectTokens).toEqual([]);

    expect(document.activeElement?.id).toBe('disconnect-cancel');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', cancelable: true }));
    expect(document.activeElement?.id).toBe('disconnect-confirm-btn');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, cancelable: true }));
    expect(document.activeElement?.id).toBe('disconnect-cancel');
    // 取消不改动任何状态。
    click('disconnect-cancel');
    expect(document.activeElement).toBe(unpair);
    expect(layer.classList.contains('hidden')).toBe(true);
    expect(await readStorage('Fullfold.bridgeToken.release')).toBe('token-1');

    // 再次确认：吊销当前 token、清空本浏览器当前槽位并回到未配对重连入口。
    unpair.click();
    click('disconnect-confirm-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('unpaired'),
      { timeout: 5000 },
    );
    expect(control.disconnectTokens).toEqual(['token-1']);
    expect(await readStorage('Fullfold.bridgeToken.release')).toBeUndefined();
    expect(await readStorage('Fullfold.bridgeToken.dev')).toBe('dev-token-preserved');
    expect(await readStorage('Fullfold.dragSaveEnabled')).toBe(false);
    expect(await readStorage('Fullfold.lastResult')).toMatchObject({ message: '保留结果' });
    expect(((await readStorage('Fullfold.offlineQueue')) as unknown[]).length).toBe(1);
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('请求连接桌面端');
    expect(document.getElementById('disconnect-confirm')?.classList.contains('hidden')).toBe(true);
    expect(document.activeElement?.id).toBe('save-article-btn');
    expect(document.getElementById('unpair-btn')?.classList.contains('hidden')).toBe(true);
  });

  it('桌面端不可用时仍可在本地断开：不调用桥、清空本浏览器 token，桌面端恢复后进入未配对', async () => {
    const control = newControl({
      healthEdition: 'dev',
      disconnectTokens: [],
      storageSeed: { 'Fullfold.dragSaveEnabled': false },
    });
    await loadPopup(control, 'ready');
    control.healthOffline = true;
    click('recheck-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('not_running'),
      { timeout: 5000 },
    );
    expect(await readStorage('Fullfold.bridgeToken.dev')).toBe('token-1');
    click('settings-toggle');
    const unpair = document.getElementById('unpair-btn') as HTMLButtonElement;
    expect(unpair.classList.contains('hidden')).toBe(false);
    unpair.click();
    expect(document.getElementById('disconnect-confirm')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('disconnect-confirm')?.textContent).toContain('正式版和开发版');
    expect(document.getElementById('disconnect-confirm')?.textContent).toContain('桌面授权仍保留');
    click('disconnect-confirm-btn');
    await vi.waitFor(
      async () => expect(await readStorage('Fullfold.bridgeToken.dev')).toBeUndefined(),
      { timeout: 5000 },
    );
    expect(control.disconnectTokens).toEqual([]);
    expect(await readStorage('Fullfold.dragSaveEnabled')).toBe(false);
    expect(document.getElementById('unpair-btn')?.classList.contains('hidden')).toBe(true);
    // 桌面端恢复后重新检测：不再显示旧「已连接」，直接给出配对入口。
    control.healthOffline = false;
    click('recheck-btn');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('unpaired'),
      { timeout: 5000 },
    );
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('未配对');
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('save-article-label')?.textContent).toBe('请求连接桌面端');
  });

  it('桌面端吊销当前浏览器 token 后：再次打开弹窗不显示旧已连接，清 token 并给出清晰重新配对入口', async () => {
    const control = newControl({ healthEdition: 'release', statusUnauthorized: true });
    await loadPopup(control, 'unpaired');
    expect(await readStorage('Fullfold.bridgeToken.release')).toBeUndefined();
    expect(document.getElementById('pair-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('pair-status')?.textContent).toContain('当前浏览器已断开连接');
    expect(document.getElementById('pair-status')?.textContent).toContain('重新连接');
    expect(document.getElementById('save-article-label')?.textContent).toBe('请求连接桌面端');
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('未配对');
  });

  it('英文环境下断开确认文案完整且无中文残留', async () => {
    const control = newControl({ lang: 'en', healthEdition: 'release' });
    await loadPopup(control, 'ready');
    click('settings-toggle');
    const unpair = document.getElementById('unpair-btn') as HTMLButtonElement;
    expect(unpair.textContent).toContain('Disconnect');
    unpair.click();
    const layer = document.getElementById('disconnect-confirm')!;
    expect(layer.classList.contains('hidden')).toBe(false);
    expect(layer.textContent).toContain('Disconnect this browser?');
    expect(layer.textContent).toContain('Past clips');
    expect(layer.textContent).toContain('pair again anytime');
    expect(layer.textContent).toContain('Cancel');
    expect(layer.textContent).not.toMatch(/[一-鿿]/);
  });

  it('弹窗四周策略：html/body/主容器共用底色，去掉外层圆角与透明边角', () => {
    const htmlBlock = popupCss.match(/html\s*\{([^}]*)\}/s)?.[1] ?? '';
    const bodyBlock = popupCss.match(/\nbody\s*\{([^}]*)\}/s)?.[1] ?? '';
    const appBlock = popupCss.match(/\.app\s*\{([^}]*)\}/s)?.[1] ?? '';
    expect(htmlBlock).toMatch(/background:\s*var\(--panel\)/);
    expect(bodyBlock).toMatch(/background:\s*var\(--panel\)/);
    expect(bodyBlock).not.toMatch(/background:\s*transparent/);
    expect(bodyBlock).toMatch(/width:\s*345px/);
    expect(bodyBlock).toMatch(/overflow:\s*hidden/);
    expect(appBlock).toMatch(/width:\s*100%/);
    expect(appBlock).toMatch(/border-radius:\s*0/);
    expect(appBlock).not.toMatch(/border-radius:\s*16px/);
    expect(appBlock).toMatch(/background:\s*var\(--panel\)/);
    expect(popupCss).not.toContain('background: transparent;\n}\n\nbody');
  });
});
