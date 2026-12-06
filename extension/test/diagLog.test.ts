import { describe, expect, it, vi } from 'vitest';
import {
  appendToRing,
  createDiagLogger,
  DIAG_EVENTS,
  DIAG_MAX_ENTRIES,
  formatDiagLog,
  storeSink,
  truncateUrl,
  type DiagEntry,
  type DiagStore,
} from '../src/lib/diagLog';
import { discoverVideos } from '../src/lib/videoDiscover';

function memoryStore(delayMs = 0): DiagStore & { entries: DiagEntry[] } {
  const wait = () => new Promise((resolve) => setTimeout(resolve, delayMs));
  const store = {
    entries: [] as DiagEntry[],
    async load() {
      await wait();
      return [...store.entries];
    },
    async save(entries: DiagEntry[]) {
      await wait();
      store.entries = [...entries];
    },
  };
  return store;
}

const quietConsole = { info: vi.fn(), warn: vi.fn(), error: vi.fn() };

describe('truncateUrl', () => {
  it('短 URL 原样保留', () => {
    expect(truncateUrl('https://a.com/x.mp4')).toBe('https://a.com/x.mp4');
  });

  it('查询串一律去掉，只保留 origin + pathname 并追加 ?…', () => {
    const url = `https://vdn3.vzuu.com/HD/abc.mp4?auth_key=${'x'.repeat(400)}&expiration=1#t=3`;
    expect(truncateUrl(url)).toBe('https://vdn3.vzuu.com/HD/abc.mp4?…');
  });

  it('短签名 URL（远小于长度上限）也不保留签名', () => {
    const url = 'https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?auth_key=1700000000-0-0-abcdef&expiration=1700003600';
    const out = truncateUrl(url);
    expect(out).toBe('https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?…');
    expect(out).not.toContain('auth_key');
    expect(out).not.toContain('abcdef');
  });

  it('去掉查询串后路径仍过长时按长度截断', () => {
    const out = truncateUrl(`https://a.com/${'p'.repeat(400)}.mp4?sig=1`, 80);
    expect(out.length).toBeLessThanOrEqual(80);
    expect(out.startsWith('https://a.com/ppp')).toBe(true);
    expect(out.endsWith('…')).toBe(true);
  });

  it('无法解析或非层级 URL 按原逻辑截断', () => {
    expect(truncateUrl('data:video/mp4;base64,AAAA')).toBe('data:video/mp4;base64,AAAA');
    expect(truncateUrl(`data:video/mp4;base64,${'A'.repeat(400)}`, 40)).toHaveLength(40);
  });
});

describe('环形缓冲', () => {
  it('appendToRing 只保留最新 200 条', () => {
    let entries: DiagEntry[] = [];
    for (let i = 0; i < 250; i += 1) {
      entries = appendToRing(entries, { time: '', level: 'info', event: `e${i}`, details: {} });
    }
    expect(entries).toHaveLength(DIAG_MAX_ENTRIES);
    expect(entries[0]!.event).toBe('e50');
    expect(entries.at(-1)!.event).toBe('e249');
  });

  it('并发写入经串行化后不丢条目，details 中的 URL 被截断', async () => {
    const store = memoryStore(1);
    const logger = createDiagLogger(storeSink(store), quietConsole);
    const longUrl = `https://a.com/v.mp4?sig=${'y'.repeat(500)}`;
    for (let i = 0; i < 205; i += 1) {
      logger.info('test.event', { i, url: longUrl, urls: [longUrl] });
    }
    await logger.flushed();
    expect(store.entries).toHaveLength(200);
    expect(store.entries[0]!.details.i).toBe(5);
    const details = store.entries[0]!.details as { url: string; urls: string[] };
    expect(details.url.length).toBeLessThan(200);
    expect(details.urls[0]!.length).toBeLessThan(200);
    expect(quietConsole.info).toHaveBeenCalled();
  });

  it('写入存储与导出的日志里不出现短签名 URL 的 auth_key 值', async () => {
    const store = memoryStore(1);
    const logger = createDiagLogger(storeSink(store), quietConsole);
    const signed = 'https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?auth_key=1700000000-0-0-abcdef&expiration=1700003600';
    logger.info('sniff.hit', { url: signed, page: 'https://www.zhihu.com/question/1?utm_source=secret' });
    await logger.flushed();
    const exported = formatDiagLog(store.entries);
    expect(exported).toContain('https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?…');
    expect(exported).not.toContain('auth_key=');
    expect(exported).not.toContain('1700000000-0-0-abcdef');
    expect(exported).not.toContain('utm_source');
  });

  it('formatDiagLog 输出可读文本', () => {
    const text = formatDiagLog([
      { time: '2026-01-01T00:00:00.000Z', level: 'warn', event: 'a.b', details: { x: 1 } },
    ]);
    expect(text).toContain('2026-01-01T00:00:00.000Z');
    expect(text).toContain('WARN');
    expect(text).toContain('a.b');
    expect(text).toContain('"x":1');
  });
});

describe('discoverVideos 诊断日志', () => {
  it('嗅探与扫描都为空时记录"未找到视频地址"（含页面 URL 与 frame 数）', async () => {
    const store = memoryStore();
    const logger = createDiagLogger(storeSink(store), quietConsole);
    const result = await discoverVideos(7, 'https://www.zhihu.com/question/1', {
      loadSniffed: async () => [],
      scanFrames: async () => [
        { frameId: 0, frameUrl: 'https://www.zhihu.com/question/1', videos: [] },
        { frameId: 3, frameUrl: 'https://ad.example.com/', videos: [] },
      ],
      logger,
    });
    await logger.flushed();
    expect(result.candidates).toEqual([]);
    const noVideo = store.entries.find((e) => e.event === DIAG_EVENTS.noVideo);
    expect(noVideo).toBeDefined();
    expect(noVideo!.level).toBe('warn');
    expect(noVideo!.details).toMatchObject({ tabId: 7, pageUrl: 'https://www.zhihu.com/question/1', frameCount: 2 });
  });

  it('记录每个 frame 的扫描结果、过滤与合并数量', async () => {
    const store = memoryStore();
    const logger = createDiagLogger(storeSink(store), quietConsole);
    const result = await discoverVideos(7, 'https://p.com/', {
      loadSniffed: async () => [{ url: 'https://cdn.com/a.m3u8', type: 'xmlhttprequest', at: 1 }],
      scanFrames: async () => [
        {
          frameId: 0,
          frameUrl: 'https://p.com/',
          videos: [
            { url: 'blob:https://p.com/1', poster: '', duration: 0, width: 0, height: 0 },
            { url: 'https://cdn.com/a.mp4', poster: '', duration: 0, width: 0, height: 0 },
          ],
        },
      ],
      logger,
    });
    await logger.flushed();
    expect(result.candidates).toHaveLength(2);
    const events = store.entries.map((e) => e.event);
    expect(events).toContain(DIAG_EVENTS.scanFrame);
    expect(events).toContain(DIAG_EVENTS.filtered);
    expect(events).toContain(DIAG_EVENTS.merged);
    expect(events).not.toContain(DIAG_EVENTS.noVideo);
    const frame = store.entries.find((e) => e.event === DIAG_EVENTS.scanFrame)!;
    expect(frame.details).toMatchObject({ frameId: 0, count: 2 });
    const merged = store.entries.find((e) => e.event === DIAG_EVENTS.merged)!;
    expect(merged.details).toMatchObject({ total: 2, saveable: 1 });
  });

  it('扫描注入失败时仍使用嗅探结果并记录错误', async () => {
    const store = memoryStore();
    const logger = createDiagLogger(storeSink(store), quietConsole);
    const result = await discoverVideos(7, 'https://p.com/', {
      loadSniffed: async () => [{ url: 'https://cdn.com/a.mp4', type: 'media', at: 1 }],
      scanFrames: async () => {
        throw new Error('Cannot access contents of the page');
      },
      logger,
    });
    await logger.flushed();
    expect(result.candidates.map((c) => c.url)).toEqual(['https://cdn.com/a.mp4']);
    expect(store.entries.some((e) => e.event === DIAG_EVENTS.scanFailed)).toBe(true);
  });
});
