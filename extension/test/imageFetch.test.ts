// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  shouldTranscodeImage,
  sniffImageFormat,
  transcodeImageBlob,
} from '../src/lib/imageFetch';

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
    const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0]);
    expect(sniffImageFormat(jpeg)).toBeNull();
    expect(sniffImageFormat(new Uint8Array())).toBeNull();
  });

  it('Content-Type 缺失时也能靠文件头触发转码判断', () => {
    expect(shouldTranscodeImage('', ftypBytes('avif'))).toBe(true);
    expect(shouldTranscodeImage('application/octet-stream', ftypBytes('avif'))).toBe(true);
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
