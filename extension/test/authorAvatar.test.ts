// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  AUTHOR_AVATAR_MAX_BYTES,
  AUTHOR_AVATAR_SIZE,
  QUOTE_AVATAR_SIZE,
  captureAuthorAvatar,
  captureQuoteAvatars,
} from '../src/lib/authorAvatar';
import { defaultEncodeIcon, planIconDraw } from '../src/lib/siteIcon';

const pngBlob = (bytes = [137, 80, 78, 71]) =>
  new Blob([new Uint8Array(bytes)], { type: 'image/png' });

function fakePng(width: number, height: number): Uint8Array {
  const bytes = new Uint8Array(33);
  bytes.set([137, 80, 78, 71, 13, 10, 26, 10], 0);
  const view = new DataView(bytes.buffer);
  view.setUint32(8, 13, false);
  bytes.set([73, 72, 68, 82], 12);
  view.setUint32(16, width, false);
  view.setUint32(20, height, false);
  return bytes;
}

function pngDimensions(dataUrl: string): { width: number; height: number } {
  const binary = atob(dataUrl.slice('data:image/png;base64,'.length));
  const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
  const view = new DataView(bytes.buffer);
  return { width: view.getUint32(16, false), height: view.getUint32(20, false) };
}

interface FakeDrawCall {
  source: unknown;
  args: number[];
}

class FakeContext2D {
  imageSmoothingEnabled = false;
  imageSmoothingQuality: ImageSmoothingQuality = 'low';
  drawImage = vi.fn((source: unknown, ...args: number[]) => {
    this.draws.push({ source, args });
  });
  clearRect = vi.fn();
  draws: FakeDrawCall[] = [];
}

class FakeOffscreenCanvas {
  static instances: FakeOffscreenCanvas[] = [];
  width: number;
  height: number;
  ctx = new FakeContext2D();
  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
    FakeOffscreenCanvas.instances.push(this);
  }
  getContext(): FakeContext2D {
    return this.ctx;
  }
  async convertToBlob(): Promise<Blob> {
    const bytes = fakePng(this.width, this.height);
    return new Blob([bytes.buffer as ArrayBuffer], { type: 'image/png' });
  }
}

function baseDeps(overrides: Record<string, unknown> = {}) {
  return {
    fetch: async () =>
      new Response(new Uint8Array([1, 2, 3, 4]), {
        status: 200,
        headers: { 'content-type': 'image/jpeg' },
      }),
    decode: async () => ({ width: 400, height: 400, close: () => {} }),
    ...overrides,
  };
}

const originalOffscreenCanvas = globalThis.OffscreenCanvas;

describe('作者头像采集', () => {
  beforeEach(() => {
    FakeOffscreenCanvas.instances = [];
    (globalThis as unknown as { OffscreenCanvas: typeof FakeOffscreenCanvas }).OffscreenCanvas =
      FakeOffscreenCanvas;
  });

  afterEach(() => {
    (globalThis as unknown as { OffscreenCanvas: unknown }).OffscreenCanvas = originalOffscreenCanvas;
  });

  it('主头像输出 192×192 PNG、引用头像保持 96×96，且走高质量多步缩放', async () => {
    expect(AUTHOR_AVATAR_SIZE).toBe(192);
    expect(QUOTE_AVATAR_SIZE).toBe(96);
    expect(AUTHOR_AVATAR_MAX_BYTES).toBe(256 * 1024);

    const toDataUrl = async (blob: Blob) =>
      `data:image/png;base64,${Buffer.from(await blob.arrayBuffer()).toString('base64')}`;
    const main = await captureAuthorAvatar(
      'https://example.com/avatar.jpg',
      baseDeps({ toDataUrl }),
      'https://example.com/post/1',
    );
    expect(main?.startsWith('data:image/png;base64,')).toBe(true);
    expect(pngDimensions(main!)).toEqual({ width: 192, height: 192 });
    const mainCanvases = FakeOffscreenCanvas.instances;
    expect(mainCanvases.map((c) => [c.width, c.height])).toEqual([
      [200, 200],
      [192, 192],
    ]);
    for (const canvas of mainCanvases) {
      expect(canvas.ctx.imageSmoothingEnabled).toBe(true);
      expect(canvas.ctx.imageSmoothingQuality).toBe('high');
    }
    const finalMain = mainCanvases[mainCanvases.length - 1]!;
    expect(finalMain.ctx.drawImage).toHaveBeenCalledWith(expect.anything(), 0, 0, 192, 192);

    FakeOffscreenCanvas.instances = [];
    const quotes = await captureQuoteAvatars(
      ['https://example.com/avatar.jpg'],
      'https://example.com/post/1',
      baseDeps({ toDataUrl }),
    );
    expect(quotes).toHaveLength(1);
    expect(pngDimensions(quotes[0]!)).toEqual({ width: 96, height: 96 });
    const quoteCanvases = FakeOffscreenCanvas.instances;
    expect(quoteCanvases[quoteCanvases.length - 1]!.width).toBe(96);
    expect(quoteCanvases[quoteCanvases.length - 1]!.height).toBe(96);
    expect(quoteCanvases.every((c) => c.ctx.imageSmoothingQuality === 'high')).toBe(true);
  });

  it('源图小于目标时按原像素 1:1 居中、不插值放大，画布仍是 192×192', async () => {
    expect(planIconDraw(1242, 1242, 192).intermediate).toEqual([
      { width: 621, height: 621 },
      { width: 311, height: 311 },
    ]);
    const plan = planIconDraw(48, 48, 192);
    expect(plan).toEqual({
      targetWidth: 48,
      targetHeight: 48,
      offsetX: 72,
      offsetY: 72,
      intermediate: [],
    });
    const nonsquare = planIconDraw(400, 200, 192);
    expect(nonsquare).toMatchObject({
      targetWidth: 192,
      targetHeight: 96,
      offsetX: 0,
      offsetY: 48,
    });

    const tiny = await defaultEncodeIcon({ width: 48, height: 48 }, 192);
    expect(tiny).not.toBeNull();
    expect(FakeOffscreenCanvas.instances).toHaveLength(1);
    const canvas = FakeOffscreenCanvas.instances[0]!;
    expect([canvas.width, canvas.height]).toEqual([192, 192]);
    expect(canvas.ctx.drawImage).toHaveBeenCalledWith(expect.anything(), 72, 72, 48, 48);
    const bytes = new Uint8Array(await tiny!.arrayBuffer());
    const view = new DataView(bytes.buffer);
    expect([view.getUint32(16, false), view.getUint32(20, false)]).toEqual([192, 192]);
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
        encode: async () =>
          new Blob([new Uint8Array(AUTHOR_AVATAR_MAX_BYTES + 1)], { type: 'image/png' }),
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

  it('X 头像先请求 _400x400，失败后回退原始 URL；仍失败返回 null', async () => {
    const seen: string[] = [];
    const ok = await captureAuthorAvatar(
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
      {
        fetch: async (input) => {
          const url = String(input);
          seen.push(url);
          if (url.includes('_400x400')) return new Response('missing', { status: 404 });
          return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
        },
        decode: async () => ({ width: 400, height: 400 }),
        encode: async () => pngBlob(),
        toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
      },
      'https://x.com/alice/status/1',
    );
    expect(ok).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(seen).toEqual([
      'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
    ]);

    // 已经升级成 _400x400 的地址（X 提取器输出）失败时也回退常见原尺寸变体。
    const fromUpgraded: string[] = [];
    const recovered = await captureAuthorAvatar(
      'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      {
        fetch: async (input) => {
          const url = String(input);
          fromUpgraded.push(url);
          if (url.includes('_400x400')) return new Response('forbidden', { status: 403 });
          return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
        },
        decode: async () => ({ width: 48, height: 48 }),
        encode: async () => pngBlob(),
        toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
      },
      'https://x.com/alice/status/1',
    );
    expect(recovered).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(fromUpgraded.slice(0, 2)).toEqual([
      'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
    ]);

    // 解码失败同样回退；两次都失败返回 null。
    const failed: string[] = [];
    const none = await captureAuthorAvatar(
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
      {
        fetch: async (input) => {
          failed.push(String(input));
          return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
        },
        decode: async () => {
          throw new Error('decode failed');
        },
      },
    );
    expect(none).toBeNull();
    expect(failed).toEqual([
      'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
    ]);
  });

  it('其他站点升级地址失败也回退原 URL（少数派缩略段升级回退）', async () => {
    const seen: string[] = [];
    const avatar = await captureAuthorAvatar(
      'https://cdnfile.sspai.com/example/avatar-alice.jpeg?imageMogr2/thumbnail/!100x100r',
      {
        fetch: async (input) => {
          const url = String(input);
          seen.push(url);
          if (!url.includes('?')) return new Response('missing', { status: 404 });
          return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
        },
        decode: async () => ({ width: 100, height: 100 }),
        encode: async () => pngBlob(),
        toDataUrl: async () => 'data:image/png;base64,iVBORw0KGgo=',
      },
      'https://sspai.com/post/1',
    );
    expect(avatar).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(seen).toEqual([
      'https://cdnfile.sspai.com/example/avatar-alice.jpeg',
      'https://cdnfile.sspai.com/example/avatar-alice.jpeg?imageMogr2/thumbnail/!100x100r',
    ]);
  });
});
