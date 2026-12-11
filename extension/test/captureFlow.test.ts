import { describe, expect, it, vi } from 'vitest';
import { deliverCapture, deliverCaptureWithReport } from '../src/lib/captureFlow';
import type { DeliverDeps } from '../src/lib/captureFlow';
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

function makeDeps(overrides: Partial<DeliverDeps> = {}): {
  deps: DeliverDeps;
  announce: ReturnType<typeof vi.fn>;
  enqueueOffline: ReturnType<typeof vi.fn>;
  clearToken: ReturnType<typeof vi.fn>;
} {
  const announce = vi.fn(async () => undefined);
  const enqueueOffline = vi.fn(async () => 3);
  const clearToken = vi.fn(async () => undefined);
  const deps: DeliverDeps = {
    loadToken: async () => 'token-1',
    probeBridge: async () => ({ ok: true, port: 47800 }),
    sendCapture: async () => ({
      ok: true,
      report: { accepted: 1, duplicates: 0, failed: [], items: [] },
    }),
    enqueueOffline,
    afterQueue: async () => undefined,
    clearToken,
    checkLimits: () => null,
    announce,
    ...overrides,
  };
  return { deps, announce, enqueueOffline, clearToken };
}

describe('deliverCapture：后台保存投递', () => {
  it('成功时把 tabId 一起传给提示层，确保原网页「正在保存」被结果覆盖', async () => {
    const { deps, announce } = makeDeps();

    const outcome = await deliverCapture(payload, '已存入 Fullfold', 42, deps);

    expect(outcome).toBe('saved');
    expect(announce).toHaveBeenCalledTimes(1);
    const [notice, , ok, tabId] = announce.mock.calls[0]!;
    expect(notice).toMatchObject({ kind: 'ok' });
    expect(ok).toBe(true);
    expect(tabId).toBe(42);
  });

  it('成功文案仍为「新增 / 重复 / 失败」，提示卡用「 · 」、日志用「，」', async () => {
    const { deps, announce } = makeDeps({
      sendCapture: async () => ({
        ok: true,
        report: { accepted: 1, duplicates: 2, failed: [{ url: 'u', reason: 'r' }], items: ['a'] },
      }),
    });

    await deliverCapture(payload, '已存入 Fullfold', 42, deps);

    const [notice, detail] = announce.mock.calls[0]!;
    expect(detail).toBe('已存入 Fullfold：新增 1，重复 2，失败 1。');
    expect((notice as { sub?: string }).sub).toBe('新增 1 · 重复 2 · 失败 1，可在桌面端收件箱查看。');
  });

  it('桌面端未运行时暂存离线队列：走警告态并保留 tabId', async () => {
    const { deps, announce, enqueueOffline } = makeDeps({
      probeBridge: async () => ({ ok: false }),
    });

    const outcome = await deliverCapture(payload, '已保存文章', 7, deps);

    expect(outcome).toBe('queued');
    expect(enqueueOffline).toHaveBeenCalledWith(payload, '已保存文章');
    const [notice, , ok, tabId] = announce.mock.calls[0]!;
    expect(notice.kind).toBe('warn');
    expect((notice as { sub?: string }).sub).toContain('3 条');
    expect(ok).toBe(false);
    expect(tabId).toBe(7);
  });

  it('离线队列提示可并入图片超限说明', async () => {
    const { deps, announce } = makeDeps({
      probeBridge: async () => ({ ok: false }),
    });

    const result = await deliverCaptureWithReport(payload, '已保存文章', 7, deps, {
      note: '本页共 644 张图片，超出单篇 500 张上限，仅前 500 张进入待同步队列',
    });

    expect(result.outcome).toBe('queued');
    const notice = announce.mock.calls[0]![0] as { sub?: string };
    expect(notice.sub).toContain('本页共 644 张图片');
    expect(notice.sub).toContain('仅前 500 张进入待同步队列');
  });

  it('配对失效时清 token 并提示重新配对', async () => {
    const { deps, announce, clearToken } = makeDeps({
      sendCapture: async () => ({ ok: false, code: 'unauthorized', message: 'unauthorized' }),
    });

    const outcome = await deliverCapture(payload, '已保存文章', null, deps);

    expect(outcome).toBe('failed');
    expect(clearToken).toHaveBeenCalledTimes(1);
    expect(announce.mock.calls[0]![0]).toMatchObject({ kind: 'warn' });
    expect(announce.mock.calls[0]![3]).toBeNull();
  });

  it('超出体积上限时不发送，直接给失败提示', async () => {
    const { deps, announce } = makeDeps({ checkLimits: () => '文章 HTML 超过 16MB，已停止发送。' });
    const sendCapture = vi.fn();
    deps.sendCapture = sendCapture;

    const outcome = await deliverCapture(payload, '已保存文章', 9, deps);

    expect(outcome).toBe('failed');
    expect(sendCapture).not.toHaveBeenCalled();
    expect(announce.mock.calls[0]![0]).toMatchObject({ kind: 'err' });
    expect(announce.mock.calls[0]![3]).toBe(9);
  });
});
