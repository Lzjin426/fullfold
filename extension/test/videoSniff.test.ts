import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  createSerialQueue,
  createSniffWriter,
  loadSniffRecord,
  loadSniffedVideos,
} from '../src/lib/videoSniff';
import { SNIFF_MAX_PER_TAB, type SniffRecord } from '../src/lib/video';

interface SessionMock {
  store: Record<string, unknown>;
  get: ReturnType<typeof vi.fn>;
  set: ReturnType<typeof vi.fn>;
  remove: ReturnType<typeof vi.fn>;
}

function installSession(): SessionMock {
  const store: Record<string, unknown> = {};
  const get = vi.fn(async (key: string | string[] | null) => {
    if (key === null) return { ...store };
    if (Array.isArray(key)) return Object.fromEntries(key.map((k) => [k, store[k]]));
    return { [key]: store[key] };
  });
  const set = vi.fn(async (items: Record<string, unknown>) => {
    Object.assign(store, items);
  });
  const remove = vi.fn(async (keys: string | string[]) => {
    for (const key of Array.isArray(keys) ? keys : [keys]) delete store[key];
  });
  vi.stubGlobal('chrome', { storage: { session: { get, set, remove } } });
  return { store, get, set, remove };
}

function item(url: string, type = 'media'): { url: string; type: string; at: number } {
  return { url, type, at: Date.now() };
}

beforeEach(() => {
  vi.unstubAllGlobals();
});

describe('嗅探记录（videoSniff）', () => {
  it('缺失或损坏的记录一律读成空记录', async () => {
    const session = installSession();
    expect(await loadSniffRecord(7)).toEqual({ pageUrl: '', items: [] });
    session.store['Fullfold.sniff.7'] = { pageUrl: 3, items: 'nope' };
    expect(await loadSniffedVideos(7)).toEqual([]);
  });

  it('record 按 URL 去重（忽略 hash），并保留最近 30 条', async () => {
    installSession();
    const writer = createSniffWriter();
    expect(await writer.record(7, item('https://cdn.example.com/a.mp4'))).toBe(true);
    expect(await writer.record(7, item('https://cdn.example.com/a.mp4#t=3'))).toBe(false);

    for (let index = 0; index <= SNIFF_MAX_PER_TAB; index += 1) {
      await writer.record(7, item(`https://cdn.example.com/${index}.mp4`));
    }
    const record = await loadSniffRecord(7);
    expect(record.items).toHaveLength(SNIFF_MAX_PER_TAB);
    // 最早的 a.mp4 已被挤出，最后一条一定在。
    expect(record.items.at(-1)?.url).toBe(`https://cdn.example.com/${SNIFF_MAX_PER_TAB}.mp4`);
    expect(record.items.some((entry) => entry.url === 'https://cdn.example.com/a.mp4')).toBe(false);
  });

  it('并发 record 经串行队列合并，不丢任何一条', async () => {
    installSession();
    const writer = createSniffWriter();
    await Promise.all(
      Array.from({ length: 20 }, (_, index) =>
        writer.record(7, item(`https://cdn.example.com/c/${index}.mp4`)),
      ),
    );
    const urls = new Set((await loadSniffedVideos(7)).map((entry) => entry.url));
    expect(urls.size).toBe(20);
  });

  it('navigate：同页（忽略 hash）不清空，换页清空，未知页有旧条目也清空', async () => {
    installSession();
    const writer = createSniffWriter();
    expect(await writer.navigate(7, 'https://example.com/post')).toBe(false);
    await writer.record(7, item('https://example.com/a.mp4'));
    expect(await writer.navigate(7, 'https://example.com/post#section')).toBe(false);
    expect((await loadSniffRecord(7)).pageUrl).toBe('https://example.com/post');
    expect((await loadSniffedVideos(7)).length).toBe(1);

    expect(await writer.navigate(7, 'https://example.com/other')).toBe(true);
    expect(await loadSniffedVideos(7)).toEqual([]);

    // 记录所属页面未知但已有条目：无法确认归属，必须清空。
    const writer2 = createSniffWriter();
    await writer2.record(8, item('https://example.com/b.mp4'));
    expect(await writer2.navigate(8, 'https://example.com/new')).toBe(true);
    expect(await loadSniffedVideos(8)).toEqual([]);

    // 未知页面且没有条目：只补记页面地址。
    expect(await writer2.navigate(9, 'https://example.com/fresh')).toBe(false);
    expect(await loadSniffRecord(9)).toEqual({ pageUrl: 'https://example.com/fresh', items: [] });
  });

  it('clear 只删单个标签页，clearAll 只清 Fullfold.sniff.* 前缀', async () => {
    const session = installSession();
    session.store['Fullfold.bridgeToken'] = 'keep-me';
    session.store['Fullfold.sniff.1'] = { pageUrl: '', items: [] };
    session.store['Fullfold.sniff.2'] = { pageUrl: '', items: [] };
    const writer = createSniffWriter();
    await writer.clear(1);
    expect(session.store['Fullfold.sniff.1']).toBeUndefined();
    expect(session.store['Fullfold.sniff.2']).toBeDefined();
    await writer.clearAll();
    expect(session.store['Fullfold.sniff.2']).toBeUndefined();
    expect(session.store['Fullfold.bridgeToken']).toBe('keep-me');
  });

  it('createSerialQueue 按入队顺序执行，前一个失败不影响后一个', async () => {
    const order: number[] = [];
    const enqueue = createSerialQueue();
    const first = enqueue(async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      order.push(1);
      throw new Error('boom');
    });
    const second = enqueue(async () => {
      order.push(2);
      return 'ok';
    });
    await expect(first).rejects.toThrow('boom');
    await expect(second).resolves.toBe('ok');
    expect(order).toEqual([1, 2]);
  });
});

describe('嗅探记录的读-改-写原子性', () => {
  it('record 与 navigate 共用同一条队列，不会互相覆盖', async () => {
    const session = installSession();
    const writer = createSniffWriter();
    const records: SniffRecord[] = [];
    await Promise.all([
      writer.navigate(3, 'https://example.com/post'),
      writer.record(3, item('https://cdn.example.com/x.mp4')),
      writer.record(3, item('https://cdn.example.com/y.mp4')),
    ]);
    records.push(await loadSniffRecord(3));
    expect(records[0]?.pageUrl).toBe('https://example.com/post');
    expect(records[0]?.items.map((entry: { url: string }) => entry.url).sort()).toEqual([
      'https://cdn.example.com/x.mp4',
      'https://cdn.example.com/y.mp4',
    ]);
    expect(session.set).toHaveBeenCalled();
  });
});
