import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { MAX_OFFLINE_FAILURES, MAX_OFFLINE_ITEMS, enqueueOffline, loadOfflineFailures } from '../src/lib/session';
import { isPermanentFailure, isRetryLater } from '../src/lib/offlinePolicy';
import type { CapturePayload } from '../src/lib/types';

function imagePayload(index: number): CapturePayload {
  return {
    kind: 'images',
    source: {
      url: `https://example.com/${index}`,
      title: `第 ${index} 条`,
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    },
    images: [],
  };
}

function installStorage(): { store: Record<string, unknown> } {
  const store: Record<string, unknown> = {};
  vi.stubGlobal('chrome', {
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
    },
  });
  return { store };
}

beforeEach(() => {
  installStorage();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('离线队列：上限与失败列表', () => {
  it('超出 20 条时最旧记录移入失败列表，绝不静默覆盖', async () => {
    for (let i = 0; i < MAX_OFFLINE_ITEMS + 1; i += 1) {
      await enqueueOffline(imagePayload(i), `记录 ${i}`);
    }
    const data = await chrome.storage.local.get('Fullfold.offlineQueue');
    const queue = data['Fullfold.offlineQueue'] as Array<{ label: string }>;
    expect(queue).toHaveLength(MAX_OFFLINE_ITEMS);
    expect(queue[0]!.label).toBe('记录 1');
    const failures = await loadOfflineFailures();
    expect(failures).toHaveLength(1);
    expect(failures[0]!.label).toBe('记录 0');
    expect(failures[0]!.reason).toContain('离线队列已满');
  });

  it('失败列表只保留最近 20 条摘要', async () => {
    // 每次只保留队列 20 条，持续入队会把溢出项不断推进失败列表；上限仍为 20。
    for (let i = 0; i < MAX_OFFLINE_ITEMS * 2 + 5; i += 1) {
      await enqueueOffline(imagePayload(i), `记录 ${i}`);
    }
    expect((await loadOfflineFailures()).length).toBe(MAX_OFFLINE_FAILURES);
  });
});

describe('离线重试分类', () => {
  it('未开桌面端 / 连接中断 / 未选库 / 5xx 一律保留等待重试', () => {
    for (const code of ['not_running', 'network_error', 'no_library', 'unavailable', 'server_error']) {
      expect(isRetryLater(code)).toBe(true);
      expect(isPermanentFailure(code)).toBe(false);
    }
  });

  it('配对失效单独处理；请求格式错误 / 超限 / 不支持才是不可恢复', () => {
    expect(isPermanentFailure('unauthorized')).toBe(false);
    for (const code of ['bad_request', 'payload_too_large', 'unsupported']) {
      expect(isRetryLater(code)).toBe(false);
      expect(isPermanentFailure(code)).toBe(true);
    }
  });
});
