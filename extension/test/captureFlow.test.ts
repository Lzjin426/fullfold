import { describe, expect, it, vi } from 'vitest';
import { deliverCapture, deliverCaptureWithReport } from '../src/lib/captureFlow';
import type { DeliverDeps } from '../src/lib/captureFlow';
import type { CapturePayload, CaptureReport } from '../src/lib/types';
import type { DeliverOutcome } from '../src/lib/captureFlow';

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
    expect(enqueueOffline).toHaveBeenCalledWith(payload, '已保存文章', expect.any(String));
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

  it('报告无新增但有重复 → exists，不宣称「已存入」', async () => {
    const { deps, announce } = makeDeps({
      sendCapture: async () => ({
        ok: true,
        report: { accepted: 0, duplicates: 1, failed: [], items: [] },
      }),
    });

    const result = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, deps);

    expect(result.outcome).toBe('exists');
    expect(result.error).toBeUndefined();
    expect(announce).toHaveBeenCalledTimes(1);
    const [notice, detail, ok, tabId] = announce.mock.calls[0]!;
    expect(notice).toMatchObject({ kind: 'ok', title: '已在库中' });
    expect((notice as { sub?: string }).sub).toBe('内容已经在库里，没有重复保存。');
    expect(detail).toContain('内容已经在库里，没有重复保存。');
    expect(ok).toBe(true);
    expect(tabId).toBe(42);
  });

  it('报告有失败项 → failed，并带出真实失败原因', async () => {
    const { deps, announce } = makeDeps({
      sendCapture: async () => ({
        ok: true,
        report: {
          accepted: 0,
          duplicates: 0,
          failed: [{ url: 'https://example.com/a.jpg', reason: '原网页拒绝访问' }],
          items: [],
        },
      }),
    });

    const result = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, deps);

    expect(result.outcome).toBe('failed');
    expect(result.error).toBe('原网页拒绝访问');
    expect(announce).toHaveBeenCalledTimes(1);
    const [notice, detail, ok] = announce.mock.calls[0]!;
    expect(notice).toMatchObject({ kind: 'err' });
    expect((notice as { sub?: string }).sub).toBe('原网页拒绝访问');
    expect(detail).toBe('原网页拒绝访问');
    expect(ok).toBe(false);
  });

  it('HTTP 200 但报告全 0 → unknown，明确提示结果未确认', async () => {
    const { deps, announce } = makeDeps({
      sendCapture: async () => ({
        ok: true,
        report: { accepted: 0, duplicates: 0, failed: [], items: [] },
      }),
    });

    const result = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, deps);

    expect(result.outcome).toBe('unknown');
    expect(result.error).toBe('桌面端没有确认保存结果，请稍后重试。');
    expect(announce).toHaveBeenCalledTimes(1);
    const [notice, , ok] = announce.mock.calls[0]!;
    expect(notice).toMatchObject({ kind: 'warn', title: '保存结果未确认' });
    expect(ok).toBe(false);
  });

  it('deferSuccess 也不能把失败/未知/已有报告判成 saved', async () => {
    const cases: Array<[CaptureReport, DeliverOutcome]> = [
      [{ accepted: 0, duplicates: 1, failed: [], items: [] }, 'exists'],
      [{ accepted: 0, duplicates: 0, failed: [{ url: 'u', reason: 'x' }], items: [] }, 'failed'],
      [{ accepted: 0, duplicates: 0, failed: [], items: [] }, 'unknown'],
    ];
    for (const [report, expected] of cases) {
      const { deps } = makeDeps({ sendCapture: async () => ({ ok: true, report: { ...report } }) });
      const result = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, deps, {
        deferSuccess: true,
      });
      expect(result.outcome).toBe(expected);
    }
  });

  it('announce 永久悬空不阻塞成功/失败/离线结果回包', async () => {
    const hanging = vi.fn(() => new Promise<void>(() => undefined));
    const success = makeDeps({ announce: hanging });
    const saved = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, success.deps);
    expect(saved.outcome).toBe('saved');
    expect(hanging).toHaveBeenCalledTimes(1);

    const failed = makeDeps({
      announce: hanging,
      sendCapture: async () => ({ ok: true, report: { accepted: 0, duplicates: 0, failed: [{ url: 'u', reason: 'x' }], items: [] } }),
    });
    const failedResult = await deliverCaptureWithReport(payload, '已存入 Fullfold', 42, failed.deps);
    expect(failedResult.outcome).toBe('failed');
    expect(hanging).toHaveBeenCalledTimes(2);

    const queued = makeDeps({ announce: hanging, probeBridge: async () => ({ ok: false }) });
    const queuedResult = await deliverCaptureWithReport(payload, '已保存文章', 7, queued.deps);
    expect(queuedResult.outcome).toBe('queued');
    expect(hanging).toHaveBeenCalledTimes(3);
  });

  it('announce 同步抛错或异步拒绝都不影响结果且不产生未捕获拒绝', async () => {
    const syncThrow = (() => {
      throw new Error('announce sync boom');
    }) as unknown as DeliverDeps['announce'];
    const syncDeps = makeDeps({ announce: syncThrow });
    await expect(deliverCaptureWithReport(payload, '已存入 Fullfold', 42, syncDeps.deps)).resolves.toMatchObject({
      outcome: 'saved',
    });

    const rejectAnnounce = vi.fn(async () => {
      throw new Error('announce async boom');
    });
    const rejectDeps = makeDeps({ announce: rejectAnnounce });
    await expect(deliverCaptureWithReport(payload, '已存入 Fullfold', 42, rejectDeps.deps)).resolves.toMatchObject({
      outcome: 'saved',
    });
    expect(rejectAnnounce).toHaveBeenCalledTimes(1);
  });
});
