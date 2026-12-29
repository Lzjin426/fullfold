// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  enrichPayloadWithImageBytes,
  fetchPreviewThumbnails,
  shouldTranscodeImage,
  sniffImageFormat,
  transcodeImageBlob,
} from '../src/lib/imageFetch';
import type { CapturePayload } from '../src/lib/types';

it('素材站原图失败时仍只向桌面提交原图地址，不取缩略图，裁切地址也不提交', async () => {
  const original = 'https://i.pinimg.com/originals/ab/cd/ef/item.jpg';
  const cropped = 'https://images.unsplash.com/photo-test?s=example&w=400&fit=crop';
  const preview = 'https://i.pinimg.com/736x/ab/cd/ef/item.jpg';
  const fetch = vi.fn(async () => new Response(null, { status: 404 }));
  const payload: CapturePayload = {
    kind: 'images',
    source: {
      url: 'https://www.pinterest.com/pin/123/', site: 'pinterest.com', title: '',
      author: null, published_at: null, excerpt: null,
    },
    images: [
      { url: original, fallback_urls: [preview], role: 'cover', alt: '', caption: '', width: 0, height: 0 },
      { url: cropped, role: 'cover', alt: '', caption: '', width: 0, height: 0 },
    ],
  };
  const out = await enrichPayloadWithImageBytes(payload, payload.source.url, undefined, { fetch, originalOnly: true });
  expect(fetch.mock.calls).toHaveLength(1);
  expect(out.fallbackCount).toBe(0);
  expect(out.payload.images.map((image) => image.url)).toEqual([original]);
  expect(out.payload.images[0].fallback_urls).toBeUndefined();
  expect(out.failed).toContainEqual({ url: cropped, reason: 'not_original' });
});

/** 构造最小 ISOBMFF 文件头：size + 'ftyp' + major brand。 */
function ftypBytes(brand: string, compatible: string[] = []): Uint8Array<ArrayBuffer> {
  const size = 16 + compatible.length * 4;
  const bytes = new Uint8Array(new ArrayBuffer(size));
  bytes[0] = (size >>> 24) & 0xff;
  bytes[1] = (size >>> 16) & 0xff;
  bytes[2] = (size >>> 8) & 0xff;
  bytes[3] = size & 0xff;
  for (let i = 0; i < 4; i += 1) bytes[4 + i] = 'ftyp'.charCodeAt(i);
  for (let i = 0; i < 4; i += 1) bytes[8 + i] = brand.charCodeAt(i);
  compatible.forEach((item, index) => {
    for (let i = 0; i < 4; i += 1) bytes[16 + index * 4 + i] = item.charCodeAt(i);
  });
  return bytes;
}

describe('imageFetch AVIF 转码', () => {
  it('按文件头识别 AVIF / AVIS，普通 JPEG 不误判', () => {
    expect(sniffImageFormat(ftypBytes('avif'))).toBe('avif');
    expect(sniffImageFormat(ftypBytes('avis'))).toBe('avif');
    // major brand 是 mif1 时靠 compatible brand 兜底。
    expect(sniffImageFormat(ftypBytes('mif1', ['avif']))).toBe('avif');
    expect(sniffImageFormat(ftypBytes('mif1', ['heic']))).toBe('heic');
    const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0]);
    expect(sniffImageFormat(jpeg)).toBeNull();
    expect(sniffImageFormat(new Uint8Array())).toBeNull();
  });

  it('只有 mif1/heif/hif1 通用容器品牌时保守识别为 heif，不猜具体编码', () => {
    expect(sniffImageFormat(ftypBytes('mif1'))).toBe('heif');
    expect(sniffImageFormat(ftypBytes('mif1', ['heif']))).toBe('heif');
    expect(sniffImageFormat(ftypBytes('heif', ['mif1']))).toBe('heif');
    expect(sniffImageFormat(ftypBytes('hif1', ['mif1']))).toBe('heif');
    expect(sniffImageFormat(ftypBytes('mif1', ['avif']))).toBe('avif');
    expect(sniffImageFormat(ftypBytes('mif1', ['heic']))).toBe('heic');
  });

  it('Content-Type 缺失时也能靠文件头触发转码判断', () => {
    expect(shouldTranscodeImage('', ftypBytes('avif'))).toBe(true);
    expect(shouldTranscodeImage('application/octet-stream', ftypBytes('avif'))).toBe(true);
    expect(shouldTranscodeImage('application/octet-stream', ftypBytes('mif1', ['heif']))).toBe(true);
    expect(shouldTranscodeImage('image/heif', ftypBytes('mif1', ['heif']))).toBe(true);
    expect(shouldTranscodeImage('image/avif', null)).toBe(true);
    expect(shouldTranscodeImage('', null)).toBe(false);
  });

  it('SVG 不再转码：原文件交给桌面端保留并生成派生 PNG', () => {
    expect(shouldTranscodeImage('image/svg+xml', null)).toBe(false);
    expect(shouldTranscodeImage('text/plain', null)).toBe(false);
  });

  it('转码结果为 WebP 时优先采用，体积为零则退回 PNG', async () => {
    const blob = new Blob([ftypBytes('avif')], { type: 'image/avif' });
    const webp = await transcodeImageBlob(blob, {
      decode: async () => ({ width: 8, height: 8, close: () => {} }),
      encode: async (_bitmap, type) => new Blob(['converted'], { type }),
    });
    expect(webp?.type).toBe('image/webp');

    const png = await transcodeImageBlob(blob, {
      decode: async () => ({ width: 8, height: 8 }),
      encode: async (_bitmap, type) =>
        type === 'image/webp' ? null : new Blob(['converted'], { type }),
    });
    expect(png?.type).toBe('image/png');
  });

  it('环境不支持解码/编码时优雅返回 null，不抛错', async () => {
    const blob = new Blob([ftypBytes('avif')], { type: 'image/avif' });
    // jsdom 没有 createImageBitmap / OffscreenCanvas：默认依赖直接跳过。
    expect(await transcodeImageBlob(blob)).toBeNull();
    // 解码抛错时同样返回 null。
    expect(
      await transcodeImageBlob(blob, {
        decode: async () => {
          throw new Error('decode failed');
        },
      }),
    ).toBeNull();
  });
});

describe('DNR Referer 规则并发隔离', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('缩略图预览与保存期图片本地化并发安装规则时不共享 ID、不互相清除', async () => {
    const hostById = new Map<number, string>();
    const conflicts: number[] = [];
    const chromeStub = {
      declarativeNetRequest: {
        RuleActionType: { MODIFY_HEADERS: 'modifyHeaders' },
        HeaderOperation: { SET: 'set' },
        ResourceType: {
          XMLHTTPREQUEST: 'xmlhttprequest',
          IMAGE: 'image',
          OTHER: 'other',
        },
        updateSessionRules: async (opts: {
          removeRuleIds?: number[];
          addRules?: Array<{ id: number; condition: { requestDomains: string[] } }>;
        }) => {
          for (const id of opts.removeRuleIds ?? []) hostById.delete(id);
          for (const rule of opts.addRules ?? []) {
            const host = rule.condition.requestDomains[0];
            const existing = hostById.get(rule.id);
            if (existing && existing !== host) conflicts.push(rule.id);
            hostById.set(rule.id, host);
          }
        },
      },
    };
    vi.stubGlobal('chrome', chromeStub);

    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const fakeFetch = async () => {
      await gate;
      return new Response(new Uint8Array([137, 80, 78, 71]), {
        status: 200,
        headers: { 'content-type': 'image/png' },
      });
    };

    const previews = fetchPreviewThumbnails(
      ['https://preview.example.com/thumb.jpg'],
      'https://page.example.com/post',
      { fetch: fakeFetch, createObjectUrl: () => 'blob:preview-thumb' },
    );
    const payload: CapturePayload = {
      kind: 'images',
      source: {
        url: 'https://page.example.com/post',
        title: '并发规则测试',
        site: 'page.example.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      images: [
        {
          url: 'https://capture.example.com/real.jpg',
          alt: '',
          caption: '',
          width: 1,
          height: 1,
          role: 'cover',
        },
      ],
    };
    const capture = enrichPayloadWithImageBytes(payload, 'https://page.example.com/post');

    await vi.waitFor(() => expect(hostById.size).toBeGreaterThanOrEqual(2), { timeout: 4000 });
    release();
    await Promise.all([previews, capture]);

    expect(conflicts, '两个在途安装不能复用同一个规则 ID').toEqual([]);
    // 各自清除后不应残留规则。
    expect(hostById.size).toBe(0);
  });

describe('实况照片伴生视频载荷', () => {
  it('图片抓取后按剩余预算抓取伴生视频并保留视频 MIME，不把视频标成 PNG', async () => {
    const requests: string[] = [];
    const fakeFetch = async (input: RequestInfo | URL) => {
      const url = String(input);
      requests.push(url);
      if (url.endsWith('.mov')) {
        return new Response(new Uint8Array([0x4d, 0x4f, 0x56, 0x31]), {
          status: 200,
          headers: { 'content-type': 'video/quicktime' },
        });
      }
      return new Response(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), {
        status: 200,
        headers: { 'content-type': 'image/png' },
      });
    };
    const payload = {
      kind: 'images' as const,
      source: {
        url: 'https://www.xiaohongshu.com/explore/example',
        title: '实况笔记',
        site: 'xiaohongshu.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      images: [
        {
          url: 'https://img.example.com/photo.png',
          alt: '实况图',
          caption: '',
          width: 4,
          height: 4,
          role: 'cover' as const,
          live_video_url: 'https://video.example.com/photo.mov',
        },
      ],
    };
    const result = await enrichPayloadWithImageBytes(
      payload as unknown as CapturePayload,
      'https://www.xiaohongshu.com/explore/example',
      undefined,
      { fetch: fakeFetch as typeof fetch },
    );
    expect(requests).toEqual([
      'https://img.example.com/photo.png',
      'https://video.example.com/photo.mov',
    ]);
    const image = result.payload.images[0] as unknown as Record<string, unknown>;
    expect(image.data_base64).toMatch(/^data:image\/png;base64,/);
    expect(image.live_video_data_base64).toMatch(/^data:video\/quicktime;base64,/);
  });
});
});
