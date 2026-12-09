// @vitest-environment jsdom
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const popupPath = ['popup.html', 'extension/popup.html']
  .map((p) => resolve(process.cwd(), p))
  .find((p) => existsSync(p));
if (!popupPath) throw new Error('找不到 popup.html，请在 extension/ 目录运行测试');
const popupHtml = readFileSync(popupPath, 'utf8');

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
  pageUrl?: string;
  hasSelection?: boolean;
  siteProbe?: Record<string, unknown> | null;
  videoEnabled?: boolean;
  videoFrames?: Array<{ frameId: number; frameUrl: string; videos: unknown[]; xSpots?: unknown[] }>;
  xTweetBody?: unknown;
  /** 按推文 ID 返回不同的 syndication 响应 */
  xTweetBodies?: Record<string, unknown>;
  /** 记录弹窗发出的 runtime 消息，用来断言视频是否真的派发 */
  runtimeMessages: Array<Record<string, unknown>>;
  videoSaveResponse?: { ok?: boolean; message?: string };
  /** 预置后台任务状态，测试顶部进度横幅 */
  sessionJobs?: unknown[];
  videoScanCalls: number;
  storageChanged?: {
    addListener: (fn: (changes: Record<string, { newValue?: unknown }>, area: string) => void) => void;
    removeListener: (fn: (changes: Record<string, { newValue?: unknown }>, area: string) => void) => void;
    emit: (changes: Record<string, { newValue?: unknown }>, area: string) => void;
  };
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

function makeStorageEvent() {
  const listeners = new Set<(changes: Record<string, { newValue?: unknown }>, area: string) => void>();
  return {
    addListener: (fn: (changes: Record<string, { newValue?: unknown }>, area: string) => void) => listeners.add(fn),
    removeListener: (fn: (changes: Record<string, { newValue?: unknown }>, area: string) => void) => listeners.delete(fn),
    emit: (changes: Record<string, { newValue?: unknown }>, area: string) => listeners.forEach((fn) => fn(changes, area)),
  };
}

function installChrome(control: Control): void {
  const store: Record<string, unknown> = { 'Fullfold.bridgeToken': 'token-1' };
  const storageChanged = makeStorageEvent();
  control.storageChanged = storageChanged;
  const profile = {
    tabs: {
      query: async () => [
        {
          id: 1,
          url: control.pageUrl ?? 'https://example.com/post',
          title: '示例文章',
          favIconUrl: 'https://example.com/favicon.ico',
        },
      ],
    },
    storage: {
      local: {
        get: async (key: string) => ({ [key]: store[key] }),
        set: async (items: Record<string, unknown>) => {
          Object.assign(store, items);
        },
        remove: async (key: string) => {
          delete store[key];
        },
      },
      onChanged: storageChanged,
      session: {
        get: async (key: string | null) => {
          if (key === null) return { 'Fullfold.videoJobs': control.sessionJobs ?? [] };
          return { [key]: key === 'Fullfold.videoJobs' ? control.sessionJobs ?? [] : store[key] };
        },
        set: async (items: Record<string, unknown>) => {
          if (items['Fullfold.videoJobs'] !== undefined) control.sessionJobs = items['Fullfold.videoJobs'] as unknown[];
          Object.assign(store, items);
        },
        remove: async (key: string | string[]) => {
          for (const k of Array.isArray(key) ? key : [key]) delete store[k];
        },
      },
    },
    runtime: {
      getURL: (path: string) => path,
      sendMessage: async (message: Record<string, unknown>) => {
        control.runtimeMessages.push(message);
        if (message.type === 'video-save') {
          return control.videoSaveResponse ?? { ok: true, jobIds: ['v1'] };
        }
        if (message.type === 'video-prefetch') return { ok: true, jobIds: [] };
        if (message.type === 'video-discard') return { ok: true };
        return { synced: 0, remaining: 0 };
      },
    },
    scripting: {
      executeScript: async (opts: {
        func?: unknown;
        args?: unknown[];
        files?: string[];
      }): Promise<Array<{ result?: unknown }>> => {
        const source = String(opts.func ?? '');
        if (opts.files) return [{ result: true }];
        if (source.includes('hasSelection')) {
          return [{ result: { hasSelection: Boolean(control.hasSelection), chars: 12 } }];
        }
        if (source.includes('probeSitePage')) {
          return [{ result: control.siteProbe ?? null }];
        }
        if (source.includes('collectPageVideos')) {
          control.videoScanCalls += 1;
          return (control.videoFrames ?? []).map((frame) => ({ frameId: frame.frameId, result: {
            frameUrl: frame.frameUrl,
            pageTitle: '示例文章',
            videos: frame.videos,
            xSpots: frame.xSpots ?? [],
          } }));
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
                images: control.siteImages ?? control.images,
              },
            },
          ];
        }
        if (source.includes('readMainWorldState')) return [{ result: null }];
        if (source.includes('extractCurrentPage')) return [{ result: articleOutput }];
        if (source.includes('__FULLFOLD_EXTRACTOR__')) return [{ result: true }];
        return [{ result: null }];
      },
    },
  };
  vi.stubGlobal('chrome', profile);

  vi.stubGlobal('fetch', async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes('/v1/health')) {
      control.healthCalls += 1;
      if (control.healthDelay > 0) await sleep(control.healthDelay);
      if (control.healthOffline) throw new TypeError('Failed to fetch');
      return json({
        app: 'fullfold',
        protocol: 3,
        library: '灵感剪藏库',
        inbox: 2,
        video_capture_enabled: Boolean(control.videoEnabled),
      });
    }
    if (url.includes('/v1/status')) {
      return json({
        library: '灵感剪藏库',
        inbox: 2,
        version: '0.2.0',
        video_capture_enabled: Boolean(control.videoEnabled),
        folders: [{ id: 'inbox', name: '收件箱', parent: null }],
        tags: ['设计系统'],
      });
    }
    if (url.includes('syndication')) {
      const id = new URL(url).searchParams.get('id') ?? '';
      const body = control.xTweetBodies?.[id] ?? control.xTweetBody;
      if (body) return json(body);
    }
    if (url.includes('/v1/check')) return json({ saved: false, id: null });
    if (url.includes('/v1/capture')) {
      control.captureCalls += 1;
      if (control.captureStatus === 413) return json({ error: 'payload too large' }, 413);
      return json({ accepted: 1, duplicates: 0, failed: [], items: [] });
    }
    // 配图抓取：返回一个极小的 PNG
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
    videoEnabled: false,
    videoFrames: [],
    xTweetBody: null,
    xTweetBodies: undefined,
    runtimeMessages: [],
    sessionJobs: undefined,
    videoSaveResponse: undefined,
    videoScanCalls: 0,
    ...overrides,
  };
}

async function loadPopup(control: Control): Promise<void> {
  document.body.innerHTML = popupBody();
  document.body.className = '';
  installChrome(control);
  vi.resetModules();
  await import('../src/popup/main');
  await vi.waitFor(
    () => expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接'),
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

beforeEach(() => {
  document.body.innerHTML = '';
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  document.body.innerHTML = '';
});

describe('弹窗：页面图片扫描', () => {
  it('扫描失败可「立即重试」，成功后同一标签页不再重复扫描', async () => {
    const control = newControl({ scanFails: 1 });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 4000,
    });
    expect(document.querySelector('.alert-title')?.textContent).toBe('无法读取这个页面的图片');
    expect(document.querySelectorAll('.img-card')).toHaveLength(0);

    const retry = buttonByText('立即重试');
    expect(retry).toBeDefined();
    retry!.click();

    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), {
      timeout: 4000,
    });
    expect(control.scanCalls).toBe(2);
    expect(document.querySelector('.alert-card.err')).toBeNull();

    click('tab-article');
    click('tab-images');
    await sleep(30);
    expect(control.scanCalls).toBe(2);
  });

  it('保存失败时可「改存精选图片」；已经在图片页时不显示这个死按钮', async () => {
    const control = newControl({ captureStatus: 413 });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), {
      timeout: 4000,
    });
    click('save-images-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.err')).not.toBeNull(), {
      timeout: 5000,
    });
    expect(buttonByText('改存精选图片')).toBeUndefined();
    expect(buttonByText('立即重试')).toBeDefined();

    click('tab-article');
    click('save-article-btn');
    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.err')).not.toBeNull(),
      { timeout: 5000 },
    );
    const fallback = buttonByText('改存精选图片');
    expect(fallback).toBeDefined();

    fallback!.click();
    await vi.waitFor(
      () => expect(document.getElementById('images-pane')?.classList.contains('hidden')).toBe(false),
      { timeout: 4000 },
    );
    expect(document.querySelector('.alert-card.err')).toBeNull();
    expect(control.scanCalls).toBe(1);
  });
});

describe('弹窗：保存结果语义', () => {
  it('离线暂存 + 图片截断时保持琥珀警告，绝不覆写成绿色成功', async () => {
    const control = newControl({ images: pageImages(60) });
    await loadPopup(control);

    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(60), {
      timeout: 5000,
    });

    // 第 51 张让 selected 超过单次上限 50
    const cards = document.querySelectorAll<HTMLButtonElement>('.img-card');
    cards[50]!.click();
    expect(buttonByText('保存所选图片（51）')).toBeDefined();

    control.healthOffline = true;
    click('save-images-btn');

    await vi.waitFor(
      () => expect(document.querySelector('.alert-card.warn')).not.toBeNull(),
      { timeout: 8000 },
    );
    const warnText = document.querySelector('.alert-card.warn')?.textContent ?? '';
    expect(warnText).toContain('离线队列');
    expect(warnText).toContain('单次最多 50 张');
    expect(document.querySelector('.alert-card.ok')).toBeNull();
  });
});

describe('弹窗：重新检测竞态', () => {
  it('检测期间刷新按钮保持禁用，重复点击不会并发探测', async () => {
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
    expect(control.healthCalls).toBe(1);
    expect(document.getElementById('bridge-badge-text')?.textContent).toBe('已连接');
  });
});


describe('弹窗：三站点主动适配', () => {
  it('Unsplash 照片页无选区自动切「页面图片」并显示识别条', async () => {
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
    await vi.waitFor(() => expect(document.getElementById('tab-images')?.classList.contains('active')).toBe(true), { timeout: 4000 });
    expect(document.getElementById('site-panel')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('site-badge')?.textContent).toContain('Unsplash');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(1), { timeout: 4000 });
    expect(control.scanCalls).toBe(1);
  });

  it('Unsplash 有选区时不切页签，保存选中部分优先且收起站点面板', async () => {
    const control = newControl({
      pageUrl: 'https://unsplash.com/photos/abc',
      hasSelection: true,
      siteProbe: {
        siteId: 'unsplash',
        siteLabel: 'Unsplash',
        pageKind: 'photo',
        badgeText: '已识别：Unsplash 照片',
        description: '已换取无裁切高清原图。',
        preferredTab: 'images',
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-panel')?.classList.contains('hidden')).toBe(true), { timeout: 4000 });
    expect(document.getElementById('tab-article')?.classList.contains('active')).toBe(true);
    expect(document.getElementById('save-selection-btn')?.classList.contains('hidden')).toBe(false);
    expect(control.scanCalls).toBe(0);
  });

  it('B 站视频页展示时间点开关并持久化 biliSaveTimestamp', async () => {
    const control = newControl({
      pageUrl: 'https://www.bilibili.com/video/BV1xx411c7mD',
      siteProbe: {
        siteId: 'bilibili',
        siteLabel: '哔哩哔哩',
        pageKind: 'video',
        badgeText: '已识别：哔哩哔哩视频',
        description: '保存高清封面、简介、分 P/章节与回跳链接（不下载视频文件）。',
        preferredTab: 'article',
        mediaTimestampSec: 323,
        toggle: {
          prefKey: 'biliSaveTimestamp',
          defaultValue: true,
          label: '记下当前播放时间点',
          hint: '生成一键回跳 05:23 的链接',
        },
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(document.getElementById('site-toggle-label')?.textContent).toBe('记下当前播放时间点');
    expect(document.getElementById('site-toggle-hint')?.textContent).toContain('05:23');
    click('site-toggle');
    await vi.waitFor(async () => {
      const stored = (await chrome.storage.local.get('biliSaveTimestamp')) as Record<string, unknown>;
      expect(stored.biliSaveTimestamp).toBe(false);
    });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存视频卡片');
    // 图片页签只看图，不应再显示「记下当前播放时间点」这类文章专用开关。
    click('tab-images');
    await vi.waitFor(
      () => expect(document.getElementById('site-toggle-row')?.classList.contains('hidden')).toBe(true),
      { timeout: 4000 },
    );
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
    await vi.waitFor(() => expect(document.getElementById('site-badge')?.textContent).toContain('小红书'), { timeout: 4000 });
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(2), { timeout: 4000 });
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存小红书笔记');
  });
});

describe('弹窗：轻量视频混排', () => {
  it('总开关关闭时零视频元素、页签仍是「页面图片」', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/a.mp4', poster: '', duration: 42, width: 1280, height: 720 }] }],
    });
    await loadPopup(control);
    expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('tab-images-label')?.textContent).toBe('页面图片');
    expect(document.querySelector('.video-card')).toBeNull();
  });

  it('开启态 X 多清晰度：默认最高，切 720 后视频卡与文章条同步', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/a/status/1',
      videoEnabled: true,
      videoFrames: [{
        frameId: 0,
        frameUrl: 'https://x.com/a/status/1',
        videos: [],
        xSpots: [{ tweetId: '1', poster: '', src: 'blob:x' }],
      }],
    });
    control.xTweetBody = {
      __typename: 'Tweet',
      user: { screen_name: 'author' },
      text: '视频',
      mediaDetails: [{
        media_url_https: 'https://pbs.twimg.com/thumb.jpg',
        video_info: {
          duration_millis: 42000,
          variants: [
            { content_type: 'video/mp4', bitrate: 5000000, url: 'https://video.twimg.com/vid/1920x1080/abc.mp4' },
            { content_type: 'video/mp4', bitrate: 2000000, url: 'https://video.twimg.com/vid/1280x720/abc.mp4' },
          ],
        },
      }],
    };
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    const select = document.getElementById('article-res-select') as HTMLSelectElement;
    expect(select.value).toBe('1080');
    expect(select.options).toHaveLength(2);
    select.value = '720';
    select.dispatchEvent(new Event('change'));
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.video-card').length).toBe(1), { timeout: 4000 });
    const cardSelect = document.querySelector('.video-card .res-select') as HTMLSelectElement;
    expect(cardSelect).toBeTruthy();
    expect(cardSelect.value).toBe('720');
    expect(document.getElementById('save-images-btn')?.textContent).toContain('保存所选到图库');
  });
});

describe('弹窗：无视频与流媒体边界', () => {
  it('普通网页单清晰度视频不渲染下拉，副标题显示 MP4 与体积', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/only.mp4', poster: '', duration: 10, width: 1280, height: 720, bitrate: 4000000 }] }],
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(document.getElementById('article-res-select')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('av-sub')?.textContent).toContain('MP4');
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.video-card').length).toBe(1), { timeout: 4000 });
    expect(document.querySelector('.video-card .res-select')).toBeNull();
  });

  it('YouTube / B 站显示温和提示，不阻塞 B 站视频卡片按钮', async () => {
    const control = newControl({
      pageUrl: 'https://www.bilibili.com/video/BV1xx411c7mD',
      videoEnabled: true,
      siteProbe: {
        siteId: 'bilibili',
        siteLabel: '哔哩哔哩',
        pageKind: 'video',
        badgeText: '已识别：哔哩哔哩视频',
        description: '保存高清封面、简介、分 P/章节与回跳链接。',
        preferredTab: 'article',
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('unsupported-note')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('save-article-label')?.textContent).toBe('保存视频卡片');
  });
});

describe('弹窗：审查回归（视频线）', () => {
  function xVideoBody(url: string, poster = 'https://pbs.twimg.com/thumb.jpg') {
    return {
      __typename: 'Tweet',
      user: { screen_name: 'author' },
      text: '视频',
      mediaDetails: [{
        media_url_https: poster,
        video_info: {
          duration_millis: 42000,
          variants: [
            { content_type: 'video/mp4', bitrate: 5000000, url: url.replace('720', '1080') },
            { content_type: 'video/mp4', bitrate: 2000000, url },
          ],
        },
      }],
    };
  }

  it('B 站流媒体站点短路：不扫视频帧、不预下载，文章照常保存', async () => {
    const control = newControl({
      pageUrl: 'https://www.bilibili.com/video/BV1xx411c7mD',
      videoEnabled: true,
      siteProbe: {
        siteId: 'bilibili',
        siteLabel: '哔哩哔哩',
        pageKind: 'video',
        badgeText: '已识别：哔哩哔哩视频',
        description: '保存高清封面、简介、分 P/章节与回跳链接。',
        preferredTab: 'article',
      },
      videoFrames: [{ frameId: 0, frameUrl: 'https://www.bilibili.com/video/BV1xx411c7mD', videos: [{ url: 'https://cdn.example.com/preview.mp4', poster: '', duration: 3, width: 320, height: 180 }] }],
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('unsupported-note')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    expect(control.videoScanCalls).toBe(0);
    expect(document.querySelector('.video-card')).toBeNull();
    click('save-article-btn');
    await vi.waitFor(() => expect(control.captureCalls).toBe(1), { timeout: 5000 });
    expect(control.runtimeMessages.filter((m) => m.type === 'video-save' || m.type === 'video-prefetch')).toHaveLength(0);
  });

  it('X 详情页媒体网格显示全页候选，文章条只计本帖视频', async () => {
    const control = newControl({
      pageUrl: 'https://x.com/main/status/1',
      videoEnabled: true,
      videoFrames: [{
        frameId: 0,
        frameUrl: 'https://x.com/main/status/1',
        videos: [],
        xSpots: [
          { tweetId: '1', poster: '', src: 'blob:main' },
          { tweetId: '2', poster: '', src: 'blob:comment' },
        ],
      }],
      xTweetBodies: {
        '1': xVideoBody('https://video.twimg.com/vid/1280x720/main.mp4'),
        '2': xVideoBody('https://video.twimg.com/vid/1280x720/comment.mp4'),
      },
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(control.videoScanCalls).toBeGreaterThan(0), { timeout: 4000 });
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.video-card')).toHaveLength(2), { timeout: 5000 });
    click('tab-article');
    await vi.waitFor(() => expect(document.getElementById('av-title')?.textContent).toBe('含 1 个视频'), { timeout: 4000 });
    expect(document.getElementById('article-video-row')?.closest('#article-pane')).not.toBeNull();
  });

  it('切到图片页签隐藏文章视频条与流媒体提示，切回文章页恢复', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/a.mp4', poster: '', duration: 10, width: 1280, height: 720 }] }],
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
    click('tab-images');
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(true), { timeout: 4000 });
    expect(document.getElementById('unsupported-note')?.classList.contains('hidden')).toBe(true);
    click('tab-article');
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(false), { timeout: 4000 });
  });

  it('纯图片页全选可以取消、再全选；关闭态也不失效', async () => {
    const control = newControl({ images: pageImages(2), videoEnabled: false });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(2), { timeout: 4000 });
    expect(document.getElementById('toggle-all')?.textContent).toBe('全不选');
    click('toggle-all');
    expect(document.querySelectorAll('.img-card.selected')).toHaveLength(0);
    expect(document.getElementById('toggle-all')?.textContent).toBe('全选');
    click('toggle-all');
    expect(document.querySelectorAll('.img-card.selected')).toHaveLength(2);
    expect(document.getElementById('toggle-all')?.textContent).toBe('全不选');
  });

  it('选区字数在切页后保留', async () => {
    const control = newControl({ hasSelection: true });
    await loadPopup(control);
    expect(document.getElementById('save-selection-label')?.textContent).toBe('保存选中部分（约 12 字）');
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), { timeout: 4000 });
    click('tab-article');
    expect(document.getElementById('save-selection-label')?.textContent).toBe('保存选中部分（约 12 字）');
  });

  it('切到整页后清空选区态并重新扫描整页视频', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      hasSelection: true,
      videoEnabled: true,
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/a.mp4', poster: '', duration: 10, width: 1280, height: 720 }] }],
    });
    await loadPopup(control);
    expect(document.getElementById('save-selection-label')?.textContent).toContain('约 12 字');
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(6), { timeout: 4000 });
    click('tab-article');
    click('full-page-btn');
    await vi.waitFor(() => expect(document.getElementById('save-selection-btn')?.classList.contains('hidden')).toBe(true), { timeout: 4000 });
    await vi.waitFor(() => expect(document.getElementById('article-video-row')?.classList.contains('hidden')).toBe(false), { timeout: 5000 });
    await vi.waitFor(() => expect(control.videoScanCalls).toBeGreaterThanOrEqual(2), { timeout: 5000 });
  }, 12000);

  it('视频卡下拉键盘/点击不误选，且提交使用用户选择的 720p URL', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      images: pageImages(1),
      videoFrames: [{
        frameId: 0,
        frameUrl: 'https://example.com/post',
        videos: [{
          url: 'https://cdn.example.com/v-1080.mp4',
          poster: '',
          duration: 10,
          width: 1920,
          height: 1080,
          variants: [
            { url: 'https://cdn.example.com/v-1080.mp4', width: 1920, height: 1080, bitrate: 5000000 },
            { url: 'https://cdn.example.com/v-720.mp4', width: 1280, height: 720, bitrate: 2000000 },
          ],
        }],
      }],
    });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelector('.video-card .res-select')).not.toBeNull(), { timeout: 4000 });
    const select = document.querySelector('.video-card .res-select') as HTMLSelectElement;
    select.value = '720';
    select.dispatchEvent(new Event('change'));
    expect(select.value).toBe('720');
    select.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await vi.waitFor(
      () => expect((document.getElementById('save-images-btn') as HTMLButtonElement).disabled).toBe(false),
      { timeout: 4000 },
    );
    click('save-images-btn');
    await vi.waitFor(() => expect(control.runtimeMessages.some((m) => m.type === 'video-save')).toBe(true), { timeout: 5000 });
    const message = control.runtimeMessages.find((m) => m.type === 'video-save') as { requests?: Array<{ videoUrl?: string }> };
    expect(message.requests?.[0]?.videoUrl).toBe('https://cdn.example.com/v-720.mp4');
  }, 12000);

  it('文章页多清晰度选 720p 后，预下载请求使用 720p URL', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      videoFrames: [{
        frameId: 0,
        frameUrl: 'https://example.com/post',
        videos: [{
          url: 'https://cdn.example.com/v-1080.mp4',
          poster: '',
          duration: 10,
          width: 1920,
          height: 1080,
          variants: [
            { url: 'https://cdn.example.com/v-1080.mp4', width: 1920, height: 1080, bitrate: 5000000 },
            { url: 'https://cdn.example.com/v-720.mp4', width: 1280, height: 720, bitrate: 2000000 },
          ],
        }],
      }],
    });
    await loadPopup(control);
    const select = document.getElementById('article-res-select') as HTMLSelectElement;
    select.value = '720';
    select.dispatchEvent(new Event('change'));
    click('save-article-btn');
    await vi.waitFor(() => expect(control.runtimeMessages.some((m) => m.type === 'video-prefetch')).toBe(true), { timeout: 5000 });
    const message = control.runtimeMessages.find((m) => m.type === 'video-prefetch') as { requests?: Array<{ videoUrl?: string }> };
    expect(message.requests?.[0]?.videoUrl).toBe('https://cdn.example.com/v-720.mp4');
  }, 12000);

  it('混排离线暂存时只保留图片离线卡，不派发视频', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      images: pageImages(1),
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/a.mp4', poster: '', duration: 10, width: 1280, height: 720 }] }],
    });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(1), { timeout: 4000 });
    await vi.waitFor(
      () => expect((document.getElementById('save-images-btn') as HTMLButtonElement).disabled).toBe(false),
      { timeout: 4000 },
    );
    // 弹窗保持在线时的视频状态，但保存瞬间桌面端不可达：图片进离线队列，视频不能假装已派发
    control.healthOffline = true;
    click('save-images-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), { timeout: 8000 });
    expect(document.querySelector('.alert-card.warn')?.textContent).toContain('视频需等桌面端运行');
    expect(Array.from(document.querySelectorAll('.alert-card.warn button')).map((btn) => btn.textContent)).not.toContain('重试');
    expect(control.runtimeMessages.some((m) => m.type === 'video-save')).toBe(false);
  }, 12000);

  it('图片已保存但视频派发失败时给专门文案，并保留视频重试', async () => {
    const control = newControl({
      pageUrl: 'https://example.com/post',
      videoEnabled: true,
      images: pageImages(1),
      videoFrames: [{ frameId: 0, frameUrl: 'https://example.com/post', videos: [{ url: 'https://cdn.example.com/a.mp4', poster: '', duration: 10, width: 1280, height: 720 }] }],
      videoSaveResponse: { ok: false, message: '桌面端拒绝' },
    });
    await loadPopup(control);
    click('tab-images');
    await vi.waitFor(() => expect(document.querySelectorAll('.img-card')).toHaveLength(1), { timeout: 4000 });
    click('save-images-btn');
    await vi.waitFor(() => expect(document.querySelector('.alert-card.warn')).not.toBeNull(), { timeout: 8000 });
    expect(document.querySelector('.alert-title')?.textContent).toContain('已保存 1 张图片，但视频未能开始下载');
    expect(control.runtimeMessages.filter((m) => m.type === 'video-save')).toHaveLength(1);
    expect(control.captureCalls).toBe(1);
  });

  it('带 attachTo 的文章视频进入终态时不抢弹独立视频已保存/未保存横幅', async () => {
    const uploading = {
      id: 'v-article',
      videoUrl: 'https://cdn.example.com/a.mp4',
      pageTitle: '示例',
      phase: 'uploading',
      received: 1024,
      total: 1024,
      message: '上传中…',
      attachTo: 'article-1',
      hold: false,
      updatedAt: 1,
    };
    const control = newControl({ sessionJobs: [uploading] });
    await loadPopup(control);
    control.sessionJobs = [{ ...uploading, phase: 'done', message: '已保存视频', updatedAt: 2 }];
    control.storageChanged?.emit(
      { 'Fullfold.videoJobs': { newValue: control.sessionJobs } },
      'session',
    );
    await sleep(30);
    expect(document.querySelector('.alert-title')?.textContent).not.toBe('视频已保存');
    expect(document.querySelector('.alert-title')?.textContent).not.toBe('视频未保存');
  }, 10000);

  it('顶部进度条区分下载总量未知与上传阶段', async () => {
    const control = newControl({
      sessionJobs: [{
        id: 'v1',
        videoUrl: 'https://cdn.example.com/a.mp4',
        pageTitle: '示例',
        phase: 'downloading',
        received: 5 * 1024 * 1024,
        total: 0,
        message: '下载中…',
        updatedAt: 1,
      }],
    });
    await loadPopup(control);
    await vi.waitFor(() => expect(document.querySelector('.alert-card.info')?.textContent).toContain('已下载 5.0 MB'), { timeout: 4000 });
    expect(document.querySelector('.alert-card.info')?.textContent).toContain('正在下载视频');
  });
});
