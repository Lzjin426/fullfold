import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { startMockBridge, type MockBridge } from './mock-bridge.mjs';
import { fetchStatus, pairBridge, probeBridge, sendCapture, sendVideoCapture } from '../src/lib/bridge';
import { createDiagLogger, DIAG_EVENTS, storeSink, type DiagEntry } from '../src/lib/diagLog';
import { downloadVideoJob, runVideoJob, uploadHeldVideoJob, type VideoJobState } from '../src/lib/videoJob';
import { buildArticlePayload, buildImagesPayload, sourceFromPage } from '../src/lib/payload';
import type { ArticleCapturePayload, ImagesCapturePayload } from '../src/lib/types';

let bridge: MockBridge;
let token = '';

beforeAll(async () => {
  bridge = await startMockBridge({ code: '123456', library: 'lib-test', inbox: 0 });
  const pair = await pairBridge(bridge.port, '123456');
  if (!pair.ok) throw new Error(`测试前置配对失败：${pair.message}`);
  token = pair.token;
});

afterAll(async () => {
  await bridge.close();
});

describe('本地桥客户端（对 mock 桥）', () => {
  it('探测 /v1/health 并识别 Fullfold', async () => {
    const probe = await probeBridge([bridge.port]);
    expect(probe.ok).toBe(true);
    if (!probe.ok) return;
    expect(probe.health.app).toBe('fullfold');
    expect(probe.health.protocol).toBe(3);
    expect(probe.health.library).toBe('lib-test');
  });

  it('没有桥时返回 not_running', async () => {
    const probe = await probeBridge([47998]);
    expect(probe.ok).toBe(false);
    if (probe.ok) return;
    expect(probe.code).toBe('not_running');
  });

  it('配对码错误返回 bad_code', async () => {
    const result = await pairBridge(bridge.port, '000000');
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('bad_code');
    expect(result.httpStatus).toBe(401);
  });

  it('GET /v1/status 返回图库与收件箱', async () => {
    const result = await fetchStatus(bridge.port, token);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.status.library).toBe('lib-test');
    expect(result.status.version).toBe('0.2.0');
  });

  it('存单图：payload 按契约发送', async () => {
    const payload = buildImagesPayload(sourceFromPage('https://example.com/post', '示例文章'), [
      { url: 'https://example.com/a.jpg', alt: '图 A', caption: '图注', width: 1200, height: 800 },
    ]);
    const result = await sendCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(1);

    const record = bridge.captures.at(-1);
    expect(record).toBeDefined();
    const body = record!.body as unknown as ImagesCapturePayload;
    expect(body).toEqual(payload);
    expect(body.images[0]).toEqual({
      url: 'https://example.com/a.jpg',
      alt: '图 A',
      caption: '图注',
      width: 1200,
      height: 800,
      role: 'cover',
    });
    console.log('[test] 单图 payload:', record!.rawBody);
  });

  it('批量存图：一次请求带多张图片', async () => {
    const payload = buildImagesPayload(sourceFromPage('https://example.com/gallery', '图集'), [
      { url: 'https://example.com/1.jpg', alt: '', caption: '', width: 640, height: 480 },
      { url: 'https://example.com/2.jpg', alt: '', caption: '', width: 640, height: 480 },
      { url: 'https://example.com/3.jpg', alt: '', caption: '', width: 640, height: 480 },
    ]);
    const result = await sendCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(3);

    const body = bridge.captures.at(-1)!.body as unknown as ImagesCapturePayload;
    expect(body.kind).toBe('images');
    expect(body.images.map((img) => img.url)).toEqual([
      'https://example.com/1.jpg',
      'https://example.com/2.jpg',
      'https://example.com/3.jpg',
    ]);
    expect(body.images.map((img) => img.role)).toEqual(['cover', 'cover', 'cover']);
    console.log('[test] 批量存图 payload:', bridge.captures.at(-1)!.rawBody);
  });

  it('存文章：markdown/html/text/元数据/图片角色', async () => {
    const payload = buildArticlePayload(
      {
        url: 'https://example.com/posts/1',
        title: '示例文章',
        site: 'example.com',
        author: '张三',
        published_at: '2026-01-02',
        excerpt: '摘要',
      },
      {
        markdown: '# 示例文章\n\n正文第一段。\n\n![图](https://example.com/inline.jpg)',
        html: '<h1>示例文章</h1><p>正文第一段。</p><p><img src="https://example.com/inline.jpg" alt="图"></p>',
        text: '示例文章 正文第一段。',
        cover: 'https://example.com/cover.jpg',
        inlineImages: ['https://example.com/inline.jpg'],
      },
    );
    const result = await sendCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(1);

    const record = bridge.captures.at(-1)!;
    expect(record.kind).toBe('article');
    const body = record.body as unknown as ArticleCapturePayload;
    expect(body.article.markdown).toContain('正文第一段');
    expect(body.article.html).toContain('<p>');
    expect(body.article.text).toContain('正文第一段');
    expect(body.article.reading_min).toBeGreaterThanOrEqual(1);
    expect(body.images).toEqual([
      { url: 'https://example.com/cover.jpg', role: 'cover' },
      { url: 'https://example.com/inline.jpg', role: 'inline' },
    ]);
    expect(body.source.author).toBe('张三');
    console.log('[test] 文章 payload:', record.rawBody);
  });

  it('无效令牌返回 unauthorized', async () => {
    const payload = buildImagesPayload(sourceFromPage('https://example.com', 't'), [
      { url: 'https://example.com/x.jpg', alt: '', caption: '', width: 1, height: 1 },
    ]);
    const result = await sendCapture(bridge.port, 'deadbeef', payload);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('unauthorized');
    expect(result.httpStatus).toBe(401);
  });

  it('收件箱计数随捕获增加', async () => {
    const result = await fetchStatus(bridge.port, token);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.status.inbox).toBe(1 + 3 + 1);
  });
});

describe('视频上传（对 mock 桥）', () => {
  const meta = {
    page_url: 'https://www.zhihu.com/question/1/answer/2',
    page_title: '知乎视频：中文标题',
    video_url: 'https://vdn3.vzuu.com/HD/abc.mp4?auth_key=1',
    tags: ['视频'],
  };

  it('旧桌面端 protocol 1 仍被识别（图片/文章可用）', async () => {
    const old = await startMockBridge({ protocol: 1 });
    try {
      const probe = await probeBridge([old.port]);
      expect(probe.ok).toBe(true);
      if (!probe.ok) return;
      expect(probe.health.protocol).toBe(1);
    } finally {
      await old.close();
    }
  });

  it('POST /v1/capture/video：原始字节 + Content-Length + UTF-8 元数据', async () => {
    const bytes = new Uint8Array([0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70]);
    const blob = new Blob([bytes], { type: 'video/mp4' });
    const result = await sendVideoCapture(bridge.port, token, blob, meta);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(1);
    expect(result.report.items).toHaveLength(1);

    const record = bridge.captures.at(-1)!;
    expect(record.kind).toBe('video');
    expect(record.body).toEqual(meta);
    expect(record.bytes).toBe(bytes.byteLength);
    expect(record.contentType).toBe('video/mp4');
  });

  it('无效令牌返回 bad_token → 需重新配对', async () => {
    const result = await sendVideoCapture(bridge.port, 'deadbeef', new Blob([new Uint8Array(4)], { type: 'video/mp4' }), meta);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('unauthorized');
    expect(result.httpStatus).toBe(401);
    expect(result.bridgeError).toBe('bad_token');
    expect(result.message).toContain('配对');
  });

  it('超过桥上限返回 413 too_large', async () => {
    const small = await startMockBridge({ code: '654321', maxVideoBytes: 4 });
    try {
      const pair = await pairBridge(small.port, '654321');
      if (!pair.ok) throw new Error(pair.message);
      const result = await sendVideoCapture(small.port, pair.token, new Blob([new Uint8Array(16)], { type: 'video/mp4' }), meta);
      expect(result.ok).toBe(false);
      if (result.ok) return;
      expect(result.httpStatus).toBe(413);
      expect(result.bridgeError).toBe('too_large');
      expect(result.message).toContain('1GB');
    } finally {
      await small.close();
    }
  });

  it('runVideoJob：浏览器内下载后整段上传，并写诊断日志', async () => {
    const entries: DiagEntry[] = [];
    const logger = createDiagLogger(
      storeSink({
        load: async () => [...entries],
        save: async (next) => {
          entries.splice(0, entries.length, ...next);
        },
      }),
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const payload = new Uint8Array(1024).fill(7);
    const fetchImpl = (async () =>
      new Response(payload, {
        status: 200,
        headers: { 'Content-Type': 'video/mp4', 'Content-Length': String(payload.byteLength) },
      })) as unknown as typeof fetch;
    const updates: VideoJobState[] = [];
    const final = await runVideoJob(
      {
        id: 'job_1',
        port: bridge.port,
        token,
        videoUrl: meta.video_url,
        pageUrl: meta.page_url,
        pageTitle: meta.page_title,
        tags: ['视频'],
      },
      { fetchImpl, logger, onUpdate: (state) => updates.push(state), progressIntervalMs: 0 },
    );
    await logger.flushed();
    expect(final.phase).toBe('done');
    expect(final.report?.accepted).toBe(1);
    expect(updates.map((u) => u.phase)).toEqual(expect.arrayContaining(['downloading', 'uploading', 'done']));
    expect(bridge.captures.at(-1)!.bytes).toBe(1024);
    const events = entries.map((e) => e.event);
    expect(events).toEqual(
      expect.arrayContaining([
        DIAG_EVENTS.downloadStart,
        DIAG_EVENTS.downloadDone,
        DIAG_EVENTS.uploadStart,
        DIAG_EVENTS.uploadDone,
      ]),
    );
  });

  it('runVideoJob：附加进文章的视频在 meta 里带 attach_to / slot / name', async () => {
    const logger = createDiagLogger(
      { write: async () => {} },
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const payload = new Uint8Array(64).fill(3);
    const fetchImpl = (async () =>
      new Response(payload, {
        status: 200,
        headers: { 'Content-Type': 'video/mp4', 'Content-Length': String(payload.byteLength) },
      })) as unknown as typeof fetch;
    const final = await runVideoJob(
      {
        id: 'job_attach',
        port: bridge.port,
        token,
        videoUrl: meta.video_url,
        pageUrl: meta.page_url,
        pageTitle: meta.page_title,
        attachTo: 'cap_article',
        slot: 1,
        name: 'clip/one].mp4',
      },
      { fetchImpl, logger, onUpdate: () => {}, progressIntervalMs: 0 },
    );
    expect(final.phase).toBe('done');
    expect(final.report?.items).toEqual(['cap_article']);
    const sent = bridge.captures.at(-1)!.body;
    expect(sent.attach_to).toBe('cap_article');
    expect(sent.slot).toBe(1);
    expect(sent.name).toBe('clipone.mp4');
  });

  it('先下载暂存、文章保存后再上传：下载阶段不碰桥，提交时带上 attach_to', async () => {
    const logger = createDiagLogger(
      { write: async () => {} },
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const payload = new Uint8Array(128).fill(5);
    const fetchImpl = (async () =>
      new Response(payload, {
        status: 200,
        headers: { 'Content-Type': 'video/mp4', 'Content-Length': String(payload.byteLength) },
      })) as unknown as typeof fetch;
    const updates: VideoJobState[] = [];
    const deps = { fetchImpl, logger, onUpdate: (state: VideoJobState) => updates.push(state), progressIntervalMs: 0 };
    const job = {
      id: 'job_hold',
      port: bridge.port,
      token,
      videoUrl: meta.video_url,
      pageUrl: meta.page_url,
      pageTitle: meta.page_title,
      slot: 0,
      name: 'held.mp4',
      hold: true,
    };
    const capturesBefore = bridge.captures.length;
    const { state, downloaded } = await downloadVideoJob(job, deps);
    expect(downloaded?.bytes).toBe(128);
    expect(state.hold).toBe(true);
    expect(updates.some((u) => u.phase === 'uploading')).toBe(false);
    expect(bridge.captures.length).toBe(capturesBefore);

    const final = await uploadHeldVideoJob({ ...job, attachTo: 'cap_later', hold: false }, downloaded!, state, deps);
    expect(final.phase).toBe('done');
    expect(final.hold).toBe(false);
    expect(final.attachTo).toBe('cap_later');
    const sent = bridge.captures.at(-1)!.body;
    expect(sent.attach_to).toBe('cap_later');
    expect(sent.slot).toBe(0);
    expect(sent.name).toBe('held.mp4');
  });

  it('下载失败时不返回数据，状态为 error', async () => {
    const logger = createDiagLogger(
      { write: async () => {} },
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const fetchImpl = (async () => new Response('forbidden', { status: 403 })) as unknown as typeof fetch;
    const { state, downloaded } = await downloadVideoJob(
      {
        id: 'job_403',
        port: bridge.port,
        token,
        videoUrl: meta.video_url,
        pageUrl: meta.page_url,
        pageTitle: meta.page_title,
        hold: true,
      },
      { fetchImpl, logger, onUpdate: () => {}, progressIntervalMs: 0 },
    );
    expect(downloaded).toBeNull();
    expect(state.phase).toBe('error');
    expect(state.skipReason).toBeUndefined();
  });

  it('runVideoJob：没有 attachTo 时 meta 不带附加字段，slot 为 null 时省略', async () => {
    const logger = createDiagLogger(
      { write: async () => {} },
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const fetchImpl = (async () =>
      new Response(new Uint8Array(8), {
        status: 200,
        headers: { 'Content-Type': 'video/mp4', 'Content-Length': '8' },
      })) as unknown as typeof fetch;
    const base = { port: bridge.port, token, videoUrl: meta.video_url, pageUrl: meta.page_url, pageTitle: '' };
    const deps = { fetchImpl, logger, onUpdate: () => {}, progressIntervalMs: 0 };
    await runVideoJob({ ...base, id: 'job_plain', slot: 2, name: 'x.mp4' }, deps);
    const plain = bridge.captures.at(-1)!.body;
    expect(plain).not.toHaveProperty('attach_to');
    expect(plain).not.toHaveProperty('slot');
    expect(plain).not.toHaveProperty('name');

    await runVideoJob({ ...base, id: 'job_tail', attachTo: 'cap_a', slot: null }, deps);
    const tail = bridge.captures.at(-1)!.body;
    expect(tail.attach_to).toBe('cap_a');
    expect(tail).not.toHaveProperty('slot');
  });

  it('runVideoJob：下载 403 时以错误结束并记录签名过期提示', async () => {
    const entries: DiagEntry[] = [];
    const logger = createDiagLogger(
      storeSink({
        load: async () => [...entries],
        save: async (next) => {
          entries.splice(0, entries.length, ...next);
        },
      }),
      { info: () => {}, warn: () => {}, error: () => {} },
    );
    const before = bridge.captures.length;
    const final = await runVideoJob(
      { id: 'job_2', port: bridge.port, token, videoUrl: meta.video_url, pageUrl: meta.page_url, pageTitle: '' },
      {
        fetchImpl: (async () => new Response('x', { status: 403 })) as unknown as typeof fetch,
        logger,
        onUpdate: () => {},
      },
    );
    await logger.flushed();
    expect(final.phase).toBe('error');
    expect(final.message).toContain('签名过期');
    expect(bridge.captures.length).toBe(before);
    const fail = entries.find((e) => e.event === DIAG_EVENTS.downloadFail)!;
    expect(fail.details).toMatchObject({ status: 403 });
    expect(String(fail.details.hint)).toContain('签名过期');
  });
});
