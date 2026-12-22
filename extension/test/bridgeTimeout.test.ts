import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CapturePayload } from '../src/lib/types';

const payload: CapturePayload = {
  kind: 'images',
  source: {
    url: 'https://example.com/post',
    title: '示例',
    site: 'example.com',
    author: null,
    published_at: null,
    excerpt: null,
  },
  images: [{ url: 'https://example.com/a.jpg', alt: '', caption: '', width: 10, height: 10, role: 'cover' }],
};

/** 响应头立刻到达，但 res.json() 永不返回，直到 AbortSignal 触发才拒绝。 */
function hangingBodyFetch(onAbort: () => void): typeof fetch {
  return ((_url: RequestInfo | URL, init?: RequestInit) => {
    const signal = init?.signal;
    const response = {
      ok: true,
      status: 200,
      json: () =>
        new Promise((_resolve, reject) => {
          signal?.addEventListener('abort', () => {
            onAbort();
            reject(Object.assign(new Error('The operation was aborted.'), { name: 'AbortError' }));
          });
        }),
    } as unknown as Response;
    return Promise.resolve(response);
  }) as unknown as typeof fetch;
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('本地桥超时覆盖响应体读取', () => {
  it('健康探测 body 悬空：500ms 后 abort 并返回 timeout，而不是永久挂起', async () => {
    let aborted = false;
    const fetchMock = vi.fn(hangingBodyFetch(() => {
      aborted = true;
    }));
    vi.stubGlobal('fetch', fetchMock);
    const { probeBridge } = await import('../src/lib/bridge');

    const result = await probeBridge([47800]);

    expect(aborted).toBe(true);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(result.ok).toBe(false);
    if (!result.ok) {
      expect(result.code).toBe('not_running');
      expect(result.ports?.[0]).toMatchObject({ port: 47800, state: 'timeout' });
    }
  });

  it('sendCapture 响应体读取悬空：45s 硬超时 abort 并映射为 network_error', async () => {
    vi.useFakeTimers();
    let aborted = false;
    const fetchMock = vi.fn(hangingBodyFetch(() => {
      aborted = true;
    }));
    vi.stubGlobal('fetch', fetchMock);
    const { sendCapture } = await import('../src/lib/bridge');

    let result: Awaited<ReturnType<typeof sendCapture>> | null = null;
    const pending = sendCapture(47800, 'token', payload).then((value) => {
      result = value;
      return value;
    });
    await vi.advanceTimersByTimeAsync(44_999);
    expect(aborted).toBe(false);
    expect(result).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    await pending;

    expect(aborted).toBe(true);
    expect(result).toMatchObject({ ok: false, code: 'network_error' });
  });
});
