import { describe, expect, it } from 'vitest';
import { captureSiteIcon, SITE_ICON_MAX_BYTES } from '../src/lib/siteIcon';

const pngBlob = (bytes = [137, 80, 78, 71]) =>
  new Blob([new Uint8Array(bytes)], { type: 'image/png' });

function okFetch() {
  return async () =>
    new Response(new Uint8Array([1, 2, 3, 4]), {
      status: 200,
      headers: { 'content-type': 'image/png' },
    });
}

describe('站点图标采集', () => {
  it('把 favIconUrl 经 64×64 PNG 转成 data URL', async () => {
    const icon = await captureSiteIcon('https://example.com/favicon.ico', {
      fetch: okFetch(),
      decode: async () => ({ width: 128, height: 128, close: () => {} }),
      encode: async () => pngBlob(),
    });
    expect(icon).toBe('data:image/png;base64,iVBORw==');
  });

  it('没有图标地址、非 http/data 协议时直接跳过', async () => {
    expect(await captureSiteIcon(undefined)).toBeNull();
    expect(await captureSiteIcon('')).toBeNull();
    expect(await captureSiteIcon('chrome://favicon/https://example.com')).toBeNull();
  });

  it('请求失败、解码失败或编码失败都返回 null，不抛错', async () => {
    expect(
      await captureSiteIcon('https://example.com/favicon.ico', {
        fetch: async () => new Response('nope', { status: 404 }),
      }),
    ).toBeNull();
    expect(
      await captureSiteIcon('https://example.com/favicon.ico', {
        fetch: okFetch(),
        decode: async () => {
          throw new Error('decode failed');
        },
      }),
    ).toBeNull();
    expect(
      await captureSiteIcon('https://example.com/favicon.ico', {
        fetch: okFetch(),
        decode: async () => ({ width: 32, height: 32 }),
        encode: async () => null,
      }),
    ).toBeNull();
  });

  it('图标超过 256KB 上限时放弃上传', async () => {
    const huge = new Uint8Array(SITE_ICON_MAX_BYTES + 1);
    expect(
      await captureSiteIcon('https://example.com/favicon.ico', {
        fetch: okFetch(),
        decode: async () => ({ width: 64, height: 64 }),
        encode: async () => new Blob([huge], { type: 'image/png' }),
      }),
    ).toBeNull();
  });

  it('编码结果不是 PNG 时不上传', async () => {
    expect(
      await captureSiteIcon('https://example.com/favicon.ico', {
        fetch: okFetch(),
        decode: async () => ({ width: 64, height: 64 }),
        encode: async () => new Blob(['webp'], { type: 'image/webp' }),
      }),
    ).toBeNull();
  });
});
