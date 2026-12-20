// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  AUTHOR_AVATAR_MAX_BYTES,
  AUTHOR_AVATAR_SIZE,
  captureAuthorAvatar,
} from '../src/lib/authorAvatar';

const pngBlob = (bytes = [137, 80, 78, 71]) =>
  new Blob([new Uint8Array(bytes)], { type: 'image/png' });

describe('作者头像采集', () => {
  it('远程头像转成 96×96 受控 PNG data URL，独立于站点图标', async () => {
    expect(AUTHOR_AVATAR_SIZE).toBe(96);
    expect(AUTHOR_AVATAR_MAX_BYTES).toBe(256 * 1024);
    const avatar = await captureAuthorAvatar('https://pbs.twimg.com/profile_images/1/a_normal.jpg', {
      fetch: async () =>
        new Response(new Uint8Array([1, 2, 3, 4]), {
          status: 200,
          headers: { 'content-type': 'image/jpeg' },
        }),
      decode: async () => ({ width: 48, height: 48, close: () => {} }),
      encode: async () => pngBlob(),
      toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
    });
    expect(avatar).toBe('data:image/png;base64,iVBORw0KGgo=');
  });

  it('没有地址、非 http/data 协议、请求失败、解码失败或超限都静默返回 null', async () => {
    expect(await captureAuthorAvatar(null)).toBeNull();
    expect(await captureAuthorAvatar('')).toBeNull();
    expect(await captureAuthorAvatar('javascript:alert(1)')).toBeNull();
    expect(
      await captureAuthorAvatar('https://example.com/a.jpg', {
        fetch: async () => new Response('nope', { status: 403 }),
      }),
    ).toBeNull();
    expect(
      await captureAuthorAvatar('https://example.com/a.jpg', {
        fetch: async () => new Response(new Uint8Array([1]), { status: 200 }),
        decode: async () => {
          throw new Error('bad image');
        },
      }),
    ).toBeNull();
    expect(
      await captureAuthorAvatar('https://example.com/a.jpg', {
        fetch: async () => new Response(new Uint8Array([1]), { status: 200 }),
        decode: async () => ({ width: 96, height: 96 }),
        encode: async () => new Blob([new Uint8Array(AUTHOR_AVATAR_MAX_BYTES + 1)], { type: 'image/png' }),
      }),
    ).toBeNull();
  });

  it('跨源头像不带 Cookie、同源带 Cookie，且原图超过 256KB 缩放后仍可正常保存', async () => {
    const seen: RequestCredentials[] = [];
    const bigRaw = new Uint8Array(400 * 1024);
    bigRaw.fill(7);
    const cross = await captureAuthorAvatar(
      'https://pbs.twimg.com/profile_images/1/hd.jpg',
      {
        fetch: async (_url, init) => {
          seen.push(init?.credentials ?? 'omit');
          return new Response(bigRaw, { status: 200, headers: { 'content-type': 'image/jpeg' } });
        },
        decode: async () => ({ width: 400, height: 400, close: () => {} }),
        encode: async () => pngBlob(),
        toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
      },
      'https://x.com/alice/status/1',
    );
    expect(cross).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(seen).toEqual(['omit']);

    const same = await captureAuthorAvatar(
      'https://example.com/avatar/alice.jpg',
      {
        fetch: async (_url, init) => {
          seen.push(init?.credentials ?? 'omit');
          return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
        },
        decode: async () => ({ width: 96, height: 96 }),
        encode: async () => pngBlob(),
        toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
      },
      'https://example.com/post/1',
    );
    expect(same).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(seen).toEqual(['omit', 'include']);
  });
});
