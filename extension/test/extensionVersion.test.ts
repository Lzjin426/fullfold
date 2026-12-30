import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  checkUrl,
  fetchStatus,
  manifestDisplayVersion,
  manifestVersion,
  sendCapture,
} from '../src/lib/bridge';
import type { CapturePayload } from '../src/lib/types';

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

function stubManifest(version: string | undefined, versionName?: string): void {
  vi.stubGlobal(
    'chrome',
    version === undefined
      ? {}
      : {
          runtime: {
            getManifest: () => ({
              version,
              ...(versionName === undefined ? {} : { version_name: versionName }),
            }),
          },
        },
  );
}

interface CapturedCall {
  url: string;
  headers: Record<string, string>;
}

/** 返回按 URL 路由的假桥，并记录每次请求的头部。 */
function stubFetch(calls: CapturedCall[]): void {
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const headers = (init?.headers ?? {}) as Record<string, string>;
    calls.push({ url, headers });
    if (url.includes('/v1/status')) {
      return json({ library: 'lib', inbox: 0, version: '0.0.2', folders: [], tags: [] });
    }
    if (url.includes('/v1/check')) {
      return json({ saved: false, id: null });
    }
    if (url.includes('/v1/capture')) {
      return json({ accepted: 1, duplicates: 0, failed: [], items: [] });
    }
    throw new Error(`unexpected url: ${url}`);
  });
}

const IMAGES_PAYLOAD: CapturePayload = {
  kind: 'images',
  source: {
    url: 'https://example.com/post',
    title: '标题',
    site: 'example.com',
    author: null,
    published_at: null,
    excerpt: null,
  },
  images: [
    { url: 'https://example.com/a.jpg', alt: 'A', caption: '', width: 10, height: 20, role: 'inline' },
  ],
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('插件版本上报', () => {
  it('status / check / capture 请求都带 X-Fullfold-Extension 清单版本与浏览器标识', async () => {
    stubManifest('0.2.1');
    vi.stubGlobal('navigator', {
      userAgent:
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
      vendor: 'Google Inc.',
    });
    const calls: CapturedCall[] = [];
    stubFetch(calls);

    const status = await fetchStatus(47800, 'token-a');
    expect(status.ok).toBe(true);
    const check = await checkUrl(47800, 'token-a', 'https://example.com/post');
    expect(check.ok).toBe(true);
    const capture = await sendCapture(47800, 'token-a', IMAGES_PAYLOAD);
    expect(capture.ok).toBe(true);

    expect(calls).toHaveLength(3);
    for (const call of calls) {
      expect(call.headers['X-Fullfold-Extension']).toBe('0.2.1');
      expect(call.headers['X-Fullfold-Browser']).toBe('chrome');
      expect(call.headers['Authorization']).toBe('Bearer token-a');
    }
  });

  it('清单版本带空白时去掉首尾空白再上报', async () => {
    stubManifest('  0.2.1 ');
    const calls: CapturedCall[] = [];
    stubFetch(calls);
    await fetchStatus(47800, 'token-a');
    expect(calls[0]?.headers['X-Fullfold-Extension']).toBe('0.2.1');
  });

  it('读不到清单版本（非扩展环境）时不发版本头，请求照常成功', async () => {
    stubManifest(undefined);
    vi.stubGlobal('navigator', {
      userAgent:
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
      vendor: 'Google Inc.',
    });
    const calls: CapturedCall[] = [];
    stubFetch(calls);
    const status = await fetchStatus(47800, 'token-a');
    expect(status.ok).toBe(true);
    expect(calls[0]?.headers['X-Fullfold-Extension']).toBeUndefined();
    // 浏览器标识不依赖清单版本，仍然上报，保证桥能按浏览器归类。
    expect(calls[0]?.headers['X-Fullfold-Browser']).toBe('chrome');
    expect(manifestVersion()).toBeUndefined();
  });

  it('getManifest 抛错时安全降级为 undefined', async () => {
    vi.stubGlobal('chrome', {
      runtime: {
        getManifest: () => {
          throw new Error('no manifest');
        },
      },
    });
    expect(manifestVersion()).toBeUndefined();
    expect(manifestDisplayVersion()).toBeUndefined();
  });

  it('version_name 只用于用户可见版本，协议上报仍用纯数字 version', async () => {
    stubManifest('0.2.7', '  0.2.7-dev+gabc1234.dirty  ');
    vi.stubGlobal('navigator', {
      userAgent:
        'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
      vendor: 'Google Inc.',
    });
    const calls: CapturedCall[] = [];
    stubFetch(calls);
    await fetchStatus(47800, 'token-a');
    expect(manifestVersion()).toBe('0.2.7');
    expect(manifestDisplayVersion()).toBe('0.2.7-dev+gabc1234.dirty');
    expect(calls[0]?.headers['X-Fullfold-Extension']).toBe('0.2.7');
  });

  it('没有 version_name 时用户可见版本回退为数字 version', () => {
    stubManifest('0.2.7');
    expect(manifestDisplayVersion()).toBe('0.2.7');
  });

  it('桌面端 426 拒绝不兼容插件时返回明确的版本提醒错误码', async () => {
    stubManifest('0.2.6');
    vi.stubGlobal('fetch', async () =>
      json({ error: 'extension_incompatible', min_extension_version: '0.2.7' }, 426),
    );
    const result = await sendCapture(47800, 'token-a', IMAGES_PAYLOAD);
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.code).toBe('extension_incompatible');
      expect(result.httpStatus).toBe(426);
      expect(result.message).toContain('更新浏览器插件');
    }
  });
});
