import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { startMockBridge, type MockBridge } from './mock-bridge.mjs';
import { fetchStatus, pairBridge, probeBridge, sendCapture, sendVideoCapture } from '../src/lib/bridge';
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
    expect(probe.health.video_capture_enabled).toBe(false);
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

  it('视频开关关闭时上传直接 403 video_capture_disabled', async () => {
    const result = await sendVideoCapture(
      bridge.port,
      token,
      new Blob([new Uint8Array([1, 2, 3])], { type: 'video/mp4' }),
      { page_url: 'https://example.com', page_title: '视频', video_url: 'https://cdn.example.com/a.mp4' },
    );
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('video_capture_disabled');
    expect(result.bridgeError).toBe('video_capture_disabled');
  });

  it('视频开关开启后按 meta 上传，bridge 收到视频字节', async () => {
    bridge.setVideoCaptureEnabled(true);
    const result = await sendVideoCapture(
      bridge.port,
      token,
      new Blob([new Uint8Array([1, 2, 3, 4])], { type: 'video/mp4' }),
      {
        page_url: 'https://example.com/post',
        page_title: '文章',
        video_url: 'https://cdn.example.com/a.mp4',
        attach_to: 'cap_1',
        slot: 0,
        name: '视频.mp4',
      },
    );
    expect(result.ok).toBe(true);
    expect(bridge.videoCaptures.at(-1)?.meta.attach_to).toBe('cap_1');
    expect(bridge.videoCaptures.at(-1)?.bytes).toBe(4);
    bridge.setVideoCaptureEnabled(false);
  });
});
