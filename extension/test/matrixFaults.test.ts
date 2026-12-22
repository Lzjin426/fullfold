// @vitest-environment jsdom
/**
 * 矩阵 5 故障注入补充回归：损坏图片 / 零字节响应 / 超大图片必须如实失败，
 * 绝不伪装成已本地化成功；超大体积视频元数据在本地就被拦下。
 */
import { describe, expect, it } from 'vitest';
import { enrichPayloadWithImageBytes, MAX_INLINE_IMAGE_BYTES } from '../src/lib/imageFetch';
import { checkVideoPayloadSize } from '../src/lib/video';
import type { CapturePayload, VideoCapturePayload } from '../src/lib/types';

function imagesPayload(urls: string[]): CapturePayload {
  return {
    kind: 'images',
    source: {
      url: 'https://example.com/post',
      title: '故障注入样本',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    },
    images: urls.map((url) => ({
      url,
      alt: '',
      caption: '',
      width: 100,
      height: 100,
      role: 'cover' as const,
    })),
  } as unknown as CapturePayload;
}

describe('矩阵 5：损坏图片与异常响应注入', () => {
  it('HTML 错误页 / 403 / 零字节 / 超限图片全部如实记入 failed，不误报本地化成功', async () => {
    const fakeFetch = async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes('html-as-image')) {
        return new Response('<html>blocked</html>', {
          status: 200,
          headers: { 'content-type': 'text/html; charset=utf-8' },
        });
      }
      if (url.includes('forbidden')) return new Response('nope', { status: 403 });
      if (url.includes('zero-byte')) {
        return new Response(new Uint8Array(0), {
          status: 200,
          headers: { 'content-type': 'image/png' },
        });
      }
      return new Response('x', {
        status: 200,
        headers: {
          'content-type': 'image/jpeg',
          'content-length': String(MAX_INLINE_IMAGE_BYTES + 1024),
        },
      });
    };
    const result = await enrichPayloadWithImageBytes(
      imagesPayload([
        'https://example.com/html-as-image',
        'https://example.com/forbidden.jpg',
        'https://example.com/zero-byte.png',
        'https://example.com/oversize.jpg',
      ]),
      'https://example.com/post',
      undefined,
      { fetch: fakeFetch as typeof fetch },
    );
    expect(result.localized).toBe(0);
    expect(result.failed).toHaveLength(4);
    const reasons = Object.fromEntries(result.failed.map((item) => [item.url.split('/').pop(), item.reason]));
    expect(reasons['html-as-image']).toBe('not_image');
    expect(reasons['forbidden.jpg']).toBe('http_403');
    expect(['network_error', 'empty_body']).toContain(reasons['zero-byte.png']);
    expect(reasons['oversize.jpg']).toBe('too_large');
    for (const image of result.payload.images as unknown as Array<Record<string, unknown>>) {
      expect(image.data_base64).toBeUndefined();
    }
  });

  it('超大体积视频元数据在本地就被拒绝，不发送到桌面桥', () => {
    const huge = {
      kind: 'video',
      source: {
        url: 'https://example.com/video',
        title: '超大视频',
        site: 'example.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      video: {
        page_url: 'https://example.com/video',
        media_url: 'https://cdn.example.com/large.mp4',
        platform: 'generic',
        expected_bytes: 4 * 1024 * 1024 * 1024,
        description: 'x'.repeat(20_000),
      },
    } as unknown as VideoCapturePayload;
    const reason = checkVideoPayloadSize(huge);
    expect(reason).toContain('16KB');
  });
});
