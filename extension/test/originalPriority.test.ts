// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { extractImageInfo } from '../src/content/imageInfo';
import { extractArticleFromHtml } from '../src/lib/article';
import { deliverCaptureWithReport, type DeliverDeps } from '../src/lib/captureFlow';
import { collectPageImages } from '../src/lib/collect';
import { describeFailure } from '../src/lib/errors';
import { adaptPayloadForReceiver } from '../src/lib/imageFeedback';
import { enrichPayloadWithImageBytes } from '../src/lib/imageFetch';
import { collectOriginalImageCandidates } from '../src/lib/imageResolve';
import type { BridgeHealth, CaptureImage, CapturePayload } from '../src/lib/types';

function payloadWith(...images: CaptureImage[]): CapturePayload {
  return {
    kind: 'images',
    source: {
      url: 'https://example.com/post',
      title: '原图测试',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    },
    images,
  };
}

function image(url: string, fallback_urls?: string[]): CaptureImage {
  return {
    url,
    alt: '',
    caption: '',
    width: 10,
    height: 10,
    role: 'cover',
    ...(fallback_urls ? { fallback_urls } : {}),
  };
}

const JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 1]);
const SMALL_JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 2]);
const AVIF = new Uint8Array([
  0, 0, 0, 16, 0x66, 0x74, 0x79, 0x70, 0x61, 0x76, 0x69, 0x66, 0, 0, 0, 1,
]);
// 只有通用 mif1/heif 品牌，没有 avif/heic 等具体编码品牌。
const GENERIC_HEIF = new Uint8Array([
  0, 0, 0, 20, 0x66, 0x74, 0x79, 0x70, 0x6d, 0x69, 0x66, 0x31, 0, 0, 0, 0,
  0x68, 0x65, 0x69, 0x66,
]);

describe('共享原图候选规则', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('拖拽/右键共用解析：链接原图 > srcset 最大候选 > currentSrc/src，并保留降级列表', () => {
    document.body.innerHTML = `
      <a href="https://example.com/img/original-4000.jpg"><img id="pic" src="https://example.com/img/small-800.jpg"
        srcset="https://example.com/img/small-800.jpg 800w, https://example.com/img/mid-1600.jpg 1600w" alt="大图"></a>
    `;
    const img = document.getElementById('pic')!;
    const info = extractImageInfo(img)!;
    expect(info.url).toBe('https://example.com/img/original-4000.jpg');
    expect(info.fallbackUrls).toEqual([
      'https://example.com/img/mid-1600.jpg',
      'https://example.com/img/small-800.jpg',
    ]);

    expect(
      collectOriginalImageCandidates({
        baseUrl: 'https://example.com/post',
        currentSrc: 'https://example.com/img/small-800.jpg',
        src: 'https://example.com/img/small-800.jpg',
        srcset: 'https://example.com/img/small-800.jpg 800w, https://example.com/img/original-4000.jpg 4000w',
      })[0],
    ).toBe('https://example.com/img/original-4000.jpg');
  });

  it('批量收集沿用链接原图并带出降级候选', async () => {
    document.body.innerHTML = `
      <a href="https://example.com/img/original-4000.jpg"><img src="https://example.com/img/small-800.jpg" srcset="https://example.com/img/small-800.jpg 800w, https://example.com/img/mid-1600.jpg 1600w" alt="批量图"></a>
    `;
    const result = await collectPageImages({ scroll: false });
    expect(result.images[0]!.url).toBe('https://example.com/img/original-4000.jpg');
    expect(result.images[0]!.fallbackUrls).toEqual([
      'https://example.com/img/mid-1600.jpg',
      'https://example.com/img/small-800.jpg',
    ]);
  });

  it('正文提取把同一张图的小规格地址升级为原图并保留候选映射', async () => {
    const html = `<!doctype html><html><head><title>原图文章</title></head><body><article>
      <h1>原图文章</h1>
      <p>这是一段足够长的正文，用来让提取器识别为文章主体，包含多个段落并说明图片来自网站原图。</p>
      <p>第二段继续补充正文内容，让正文分数足够高，不会被过滤成空页面，也不会误判为导航或页脚内容。</p>
      <figure><a href="https://example.com/img/original-4000.jpg"><img src="https://example.com/img/small-800.jpg" srcset="https://example.com/img/small-800.jpg 800w, https://example.com/img/mid-1600.jpg 1600w" alt="正文图"></a></figure>
      <p>第三段正文继续说明原图优先保存规则，降级候选用途是原图访问受限时的备用选择。</p>
    </article></body></html>`;
    const res = await extractArticleFromHtml('https://example.com/post', '原图文章', html);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    const primary = 'https://example.com/img/original-4000.jpg';
    expect(res.article.inlineImages).toContain(primary);
    expect(res.article.inlineImages).not.toContain('https://example.com/img/small-800.jpg');
    expect(res.article.imageFallbacks?.[primary]).toEqual(
      expect.arrayContaining([
        'https://example.com/img/mid-1600.jpg',
        'https://example.com/img/small-800.jpg',
      ]),
    );
    expect(res.article.markdown).toContain(primary);
  });
});

describe('扩展图片本地化：原图优先、独立预览与如实降级', () => {
  it('普通原图字节原样本地化，不额外生成预览', async () => {
    const res = await enrichPayloadWithImageBytes(
      payloadWith(image('https://example.com/original-4000.jpg')),
      'https://example.com/post',
      undefined,
      {
        fetch: (async () =>
          new Response(JPEG, { status: 200, headers: { 'content-type': 'image/jpeg' } })) as typeof fetch,
      },
    );
    expect(res.fallbackCount).toBe(0);
    expect(res.payload.images[0]!.data_base64).toBe(
      `data:image/jpeg;base64,${btoa(String.fromCharCode(...JPEG))}`,
    );
    expect(res.payload.images[0]!.preview_data_base64).toBeUndefined();
  });

  it('AVIF 保留原始字节，另生成独立 WebP 预览，不覆盖原图', async () => {
    const res = await enrichPayloadWithImageBytes(
      payloadWith(image('https://example.com/original-4000.avif')),
      'https://example.com/post',
      undefined,
      {
        fetch: (async () =>
          new Response(AVIF, { status: 200, headers: { 'content-type': 'image/avif' } })) as typeof fetch,
        transcode: {
          decode: async () => ({ width: 8, height: 8, close: () => {} }),
          encode: async (_bitmap, type) => new Blob(['preview'], { type }),
        },
      },
    );
    expect(res.fallbackCount).toBe(0);
    const out = res.payload.images[0]!;
    expect(out.data_base64).toBe(
      `data:image/avif;base64,${btoa(String.fromCharCode(...AVIF))}`,
    );
    expect(out.preview_data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
  });

  it('只有 mif1/heif 通用品牌时保守保留为 image/heif 原图并生成独立预览', async () => {
    for (const contentType of ['application/octet-stream', 'image/heif', 'image/avif']) {
      const res = await enrichPayloadWithImageBytes(
        payloadWith(image('https://example.com/generic.heif')),
        'https://example.com/post',
        undefined,
        {
          fetch: (async () =>
            new Response(GENERIC_HEIF, {
              status: 200,
              headers: { 'content-type': contentType },
            })) as typeof fetch,
          transcode: {
            decode: async () => ({ width: 8, height: 8, close: () => {} }),
            encode: async (_bitmap, type) => new Blob(['preview'], { type }),
          },
        },
      );
      expect(res.fallbackCount).toBe(0);
      const out = res.payload.images[0]!;
      expect(out.data_base64).toBe(
        `data:image/heif;base64,${btoa(String.fromCharCode(...GENERIC_HEIF))}`,
      );
      expect(out.preview_data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    }
  });

  it('主原图 403 时按候选降级到较小可用版本，并记录 fallbackCount', async () => {
    const called: string[] = [];
    const fakeFetch = (async (input: RequestInfo | URL) => {
      const url = String(input);
      called.push(url);
      if (url.endsWith('original-4000.jpg')) return new Response('', { status: 403 });
      return new Response(SMALL_JPEG, { status: 200, headers: { 'content-type': 'image/jpeg' } });
    }) as typeof fetch;
    const res = await enrichPayloadWithImageBytes(
      payloadWith(
        image('https://example.com/original-4000.jpg', ['https://example.com/small-800.jpg']),
      ),
      'https://example.com/post',
      undefined,
      { fetch: fakeFetch },
    );
    expect(called).toEqual([
      'https://example.com/original-4000.jpg',
      'https://example.com/small-800.jpg',
    ]);
    expect(res.fallbackCount).toBe(1);
    expect(res.fallbacks).toEqual([
      {
        url: 'https://example.com/original-4000.jpg',
        usedUrl: 'https://example.com/small-800.jpg',
        reason: 'http_403',
      },
    ]);
    const out = res.payload.images[0]!;
    expect(out.data_base64).toBe(
      `data:image/jpeg;base64,${btoa(String.fromCharCode(...SMALL_JPEG))}`,
    );
    expect(out.fallback_urls).toContain('https://example.com/small-800.jpg');
  });

  it('浏览器无法为 AVIF 生成预览时不覆盖原图：有候选则降级，无候选则如实失败', async () => {
    const noPreview = {
      decode: async () => ({ width: 8, height: 8 }),
      encode: async () => null,
    };
    const primaryOnly = await enrichPayloadWithImageBytes(
      payloadWith(image('https://example.com/photo.avif')),
      'https://example.com/post',
      undefined,
      {
        fetch: (async () =>
          new Response(AVIF, { status: 200, headers: { 'content-type': 'image/avif' } })) as typeof fetch,
        transcode: noPreview,
      },
    );
    expect(primaryOnly.localized).toBe(0);
    expect(primaryOnly.failed[0]).toEqual({
      url: 'https://example.com/photo.avif',
      reason: 'preview_unavailable',
    });
    expect(primaryOnly.payload.images[0]!.data_base64).toBeUndefined();
    expect(primaryOnly.payload.images[0]!.preview_data_base64).toBeUndefined();

    const withFallback = await enrichPayloadWithImageBytes(
      payloadWith(image('https://example.com/photo.avif', ['https://example.com/photo-800.jpg'])),
      'https://example.com/post',
      undefined,
      {
        fetch: (async (input: RequestInfo | URL) => {
          if (String(input).endsWith('.avif')) {
            return new Response(AVIF, { status: 200, headers: { 'content-type': 'image/avif' } });
          }
          return new Response(SMALL_JPEG, { status: 200, headers: { 'content-type': 'image/jpeg' } });
        }) as typeof fetch,
        transcode: noPreview,
      },
    );
    expect(withFallback.fallbackCount).toBe(1);
    expect(withFallback.payload.images[0]!.fallback_urls).toContain(
      'https://example.com/photo-800.jpg',
    );
  });

  it('主原图超 12MB 时不静默换小图，留给桌面端直连原图', async () => {
    const called: string[] = [];
    const res = await enrichPayloadWithImageBytes(
      payloadWith(image('https://example.com/huge.jpg', ['https://example.com/small-800.jpg'])),
      'https://example.com/post',
      undefined,
      {
        fetch: (async (input: RequestInfo | URL) => {
          called.push(String(input));
          return new Response('', {
            status: 200,
            headers: { 'content-type': 'image/jpeg', 'content-length': '12800000' },
          });
        }) as typeof fetch,
      },
    );
    expect(called).toEqual(['https://example.com/huge.jpg']);
    expect(res.failed[0]?.reason).toBe('too_large');
    expect(res.payload.images[0]!.data_base64).toBeUndefined();
  });
});

describe('旧桌面端兼容与降级提示', () => {
  const modernPayload = () =>
    payloadWith({
      ...image('https://example.com/photo.avif'),
      data_base64: 'data:image/avif;base64,AAAA',
      preview_data_base64: 'data:image/webp;base64,cHJldmlldw==',
    });

  it('新桌面端声明 original_preview 时原样发送原图 + 预览，不提示转换', () => {
    const payload = modernPayload();
    const health: BridgeHealth = {
      app: 'Fullfold',
      protocol: 4,
      library: null,
      inbox: 0,
      capabilities: { original_preview: true },
    };
    const adapted = adaptPayloadForReceiver(payload, health);
    expect(adapted.payload).toBe(payload);
    expect(adapted.converted).toBe(0);
    expect(adapted.notes).toEqual([]);
  });

  it('旧桌面端缺能力时把现代格式降级为预览字节并给出明确转换说明', () => {
    const payload = modernPayload();
    const adapted = adaptPayloadForReceiver(payload, { app: 'Fullfold', protocol: 4, library: null, inbox: 0 });
    expect(adapted.converted).toBe(1);
    expect(adapted.formats).toBe('WebP');
    expect(adapted.payload.images[0]!.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
    expect(adapted.payload.images[0]!.preview_data_base64).toBeUndefined();
    expect(adapted.notes[0]).toContain('格式已转换');
    expect(adapted.notes[0]).toContain('原图未保留');
    // 不修改原载荷，离线队列可安全复用。
    expect(payload.images[0]!.data_base64).toBe('data:image/avif;base64,AAAA');
  });

  it('保存投递把转换降级与候选降级写进提示与返回结果', async () => {
    const announce = vi.fn(async (..._args: unknown[]) => undefined);
    const deps: DeliverDeps = {
      loadToken: async () => 'token-1',
      probeBridge: async () => ({
        ok: true,
        port: 47800,
        health: { app: 'Fullfold', protocol: 4, library: null, inbox: 0 },
      }),
      sendCapture: async (_port, _token, sent) => {
        expect(sent.images[0]!.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
        expect(sent.images[0]!.preview_data_base64).toBeUndefined();
        return {
          ok: true,
          report: { accepted: 1, duplicates: 0, failed: [], items: ['a'] },
        };
      },
      enqueueOffline: async () => 0,
      afterQueue: async () => undefined,
      clearToken: async () => undefined,
      checkLimits: () => null,
      announce,
    };
    const result = await deliverCaptureWithReport(modernPayload(), '已存入 Fullfold', 1, deps, {
      degradationNotes: ['原图不可用，已降级改用较小可用版本 1 张'],
    });
    expect(result.outcome).toBe('saved');
    expect(result.degraded).toBe(true);
    expect(result.note).toContain('原图不可用');
    expect(result.note).toContain('格式已转换');
    const detail = String(announce.mock.calls[0]?.[1] ?? '');
    expect(detail).toContain('原图不可用');
    expect(detail).toContain('格式已转换');
  });

  it('旧桌面端重复条目不声称已转换原图，也不返回转换降级结果', async () => {
    const announce = vi.fn(async (..._args: unknown[]) => undefined);
    const deps: DeliverDeps = {
      loadToken: async () => 'token-1',
      probeBridge: async () => ({
        ok: true,
        port: 47800,
        health: { app: 'Fullfold', protocol: 4, library: null, inbox: 0 },
      }),
      sendCapture: async (_port, _token, sent) => {
        expect(sent.images[0]!.data_base64).toBe('data:image/webp;base64,cHJldmlldw==');
        return {
          ok: true,
          report: { accepted: 0, duplicates: 1, failed: [], items: ['existing-1'] },
        };
      },
      enqueueOffline: async () => 0,
      afterQueue: async () => undefined,
      clearToken: async () => undefined,
      checkLimits: () => null,
      announce,
    };
    const result = await deliverCaptureWithReport(modernPayload(), '已存入 Fullfold', 1, deps);
    expect(result.outcome).toBe('exists');
    expect(result.degraded).toBeUndefined();
    expect(result.note).toBeUndefined();
    expect(JSON.stringify(announce.mock.calls)).not.toContain('格式已转换');
    expect(JSON.stringify(announce.mock.calls)).not.toContain('原图未保留');
  });

  it('新错误码有清晰中文说明，尺寸超限包含 too_large 变体', () => {
    expect(describeFailure('modern_preview_required').message).toContain('无法为这张 AVIF/HEIC 原图生成预览');
    expect(describeFailure('modern_preview_invalid').message).toContain('预览图无效');
    expect(describeFailure('too_large').message).toContain('单次上限');
  });
});
