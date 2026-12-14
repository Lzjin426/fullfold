import { afterEach, describe, expect, it, vi } from 'vitest';
import { startMockBridge } from './mock-bridge.mjs';
import { fetchStatus, pollPairing, probeBridge, requestPairing } from '../src/lib/bridge';
import {
  clearToken,
  loadToken,
  saveToken,
  tokenKeyFor,
} from '../src/lib/session';

function installStorage(initial: Record<string, unknown> = {}): Record<string, unknown> {
  const store = { ...initial };
  vi.stubGlobal('chrome', {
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
  });
  return store;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('双版本 token 独立存储', () => {
  it('正式版与开发版各自独立保存、读取、清除，互不覆盖', async () => {
    const store = installStorage();
    expect(tokenKeyFor('release')).toBe('Fullfold.bridgeToken.release');
    expect(tokenKeyFor('dev')).toBe('Fullfold.bridgeToken.dev');
    expect(tokenKeyFor('unknown')).toBe('Fullfold.bridgeToken');

    await saveToken('release-token', 'release');
    await saveToken('dev-token', 'dev');
    expect(await loadToken('release')).toBe('release-token');
    expect(await loadToken('dev')).toBe('dev-token');
    expect(store['Fullfold.bridgeToken.release']).toBe('release-token');
    expect(store['Fullfold.bridgeToken.dev']).toBe('dev-token');

    await clearToken('dev');
    expect(await loadToken('dev')).toBeNull();
    expect(await loadToken('release')).toBe('release-token');
    // 不传 edition 时按正式版优先找任意已存 token（离线队列判定）。
    expect(await loadToken()).toBe('release-token');
  });

  it('旧版统一 key 首次被正式版读取时自动迁移，开发版不会借用', async () => {
    const store = installStorage({ 'Fullfold.bridgeToken': 'legacy-token' });
    expect(await loadToken('dev')).toBeNull();
    expect(store['Fullfold.bridgeToken.release']).toBeUndefined();
    expect(await loadToken('release')).toBe('legacy-token');
    expect(store['Fullfold.bridgeToken.release']).toBe('legacy-token');
    expect(store['Fullfold.bridgeToken']).toBeUndefined();
    expect(await loadToken('dev')).toBeNull();
    expect(await loadToken('release')).toBe('legacy-token');
  });
});

describe('方案 A 自动匹配客户端（对 mock 桥）', () => {
  it('创建请求 → 待确认 → 允许 → 轮询拿到 token 并可用', async () => {
    const bridge = await startMockBridge({ port: 0, edition: 'release' });
    try {
      const created = await requestPairing(bridge.port, 'req-auto-0001');
      expect(created.ok).toBe(true);
      if (!created.ok) return;
      expect(created.requestId).toBe('req-auto-0001');
      expect(bridge.pairRequestLog).toHaveLength(1);
      expect(bridge.pairRequestLog[0]).toMatchObject({ requestId: 'req-auto-0001' });

      const pending = await pollPairing(bridge.port, 'req-auto-0001');
      expect(pending).toEqual({ ok: true, status: 'pending' });

      // 同一 request_id 重试幂等；不同 id 并发被拒。
      const again = await requestPairing(bridge.port, 'req-auto-0001');
      expect(again.ok).toBe(true);
      const busy = await requestPairing(bridge.port, 'req-auto-0002');
      expect(busy.ok).toBe(false);
      if (busy.ok) return;
      expect(busy.code).toBe('pair_pending');

      expect(bridge.approvePairRequest('req-auto-0001')).toBe(true);
      const approved = await pollPairing(bridge.port, 'req-auto-0001');
      expect(approved.ok).toBe(true);
      if (!approved.ok) return;
      expect(approved.status).toBe('approved');
      expect(approved.token?.length).toBe(64);
      const status = await fetchStatus(bridge.port, approved.token!);
      expect(status.ok).toBe(true);
    } finally {
      await bridge.close();
    }
  });

  it('拒绝后轮询返回 rejected，且不签发 token', async () => {
    const bridge = await startMockBridge({ port: 0, pairRequestCooldownMs: 0 });
    try {
      const created = await requestPairing(bridge.port, 'req-reject-0001');
      expect(created.ok).toBe(true);
      expect(bridge.rejectPairRequest('req-reject-0001')).toBe(true);
      const rejected = await pollPairing(bridge.port, 'req-reject-0001');
      expect(rejected.ok).toBe(true);
      if (!rejected.ok) return;
      expect(rejected.status).toBe('rejected');
      expect(rejected.token).toBeUndefined();
    } finally {
      await bridge.close();
    }
  });

  it('普通网页 Origin 被桥拒绝（CSRF 防护）', async () => {
    const bridge = await startMockBridge({ port: 0 });
    try {
      const res = await fetch(`http://127.0.0.1:${bridge.port}/v1/pair/request`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Origin: 'https://evil.example',
          'X-Fullfold-Client': 'extension',
        },
        body: JSON.stringify({ request_id: 'req-evil-0001', browser: 'chrome' }),
      });
      expect(res.status).toBe(403);
      expect(bridge.pairRequestLog).toHaveLength(0);
    } finally {
      await bridge.close();
    }
  });

  it('正式版与开发版同时在线：只向正式版发请求，绝不双弹', async () => {
    const release = await startMockBridge({ port: 0, edition: 'release' });
    const dev = await startMockBridge({ port: 0, edition: 'dev' });
    try {
      // 入参顺序模拟扩展的固定优先级：正式版端口在前、开发版在后。
      const probe = await probeBridge([release.port, dev.port]);
      expect(probe.ok).toBe(true);
      if (!probe.ok) return;
      expect(probe.port).toBe(release.port);
      expect(probe.health.edition).toBe('release');

      const created = await requestPairing(probe.port, 'req-priority-0001');
      expect(created.ok).toBe(true);
      expect(release.pairRequestLog).toHaveLength(1);
      expect(dev.pairRequestLog).toHaveLength(0);

      // 正式版不在线时才回退开发版。
      const devOnly = await probeBridge([release.port + 1000, dev.port]);
      expect(devOnly.ok).toBe(true);
      if (devOnly.ok) expect(devOnly.health.edition).toBe('dev');
    } finally {
      await release.close();
      await dev.close();
    }
  });
});
