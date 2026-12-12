// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  captureBestSiteIcon,
  captureSiteIcon,
  collectIconCandidates,
  defaultSiteIconUrl,
  SITE_ICON_MAX_BYTES,
} from '../src/lib/siteIcon';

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

describe('站点图标候选（通用采集，不按站点适配）', () => {
  const parseHead = (html: string): Document =>
    new DOMParser().parseFromString(`<!doctype html><html><head>${html}</head><body></body></html>`, 'text/html');

  it('优先 apple-touch-icon，其次普通 icon，按页面顺序去重', () => {
    const doc = parseHead(`
      <link rel="icon" href="/favicon-32.png">
      <link rel="apple-touch-icon" href="/apple-touch-icon.png">
      <link rel="shortcut icon" href="favicon.ico">
      <link rel="stylesheet" href="/style.css">
      <link rel="icon" href="https://cdn.example.com/icon.png">
      <link rel="icon" href="https://www.example.com/favicon-32.png">
      <link rel="apple-touch-icon" href="https://www.example.com/apple-touch-icon.png">
    `);
    expect(collectIconCandidates(doc, 'https://www.example.com/post/1')).toEqual([
      'https://www.example.com/apple-touch-icon.png',
      'https://www.example.com/favicon-32.png',
      'https://www.example.com/post/favicon.ico',
      'https://cdn.example.com/icon.png',
    ]);
  });

  it('忽略 data: 与非法 href', () => {
    const doc = parseHead(`
      <link rel="icon" href="data:image/png;base64,AAAA">
      <link rel="icon" href="javascript:alert(1)">
      <link rel="icon" href="">
    `);
    expect(collectIconCandidates(doc, 'https://example.com/')).toEqual([]);
  });

  it('站点根 favicon 兜底只认 http(s)', () => {
    expect(defaultSiteIconUrl('https://www.example.com/a/b?c=1')).toBe('https://www.example.com/favicon.ico');
    expect(defaultSiteIconUrl('chrome://newtab')).toBeNull();
  });

  it('按顺序尝试，第一个成功即返回', async () => {
    const tried: string[] = [];
    const icon = await captureBestSiteIcon(
      [null, 'https://a.example/favicon.ico', 'https://b.example/favicon.ico'],
      {
        fetch: async (url) => {
          tried.push(String(url));
          if (String(url).includes('a.example')) return new Response('nope', { status: 404 });
          return new Response(new Uint8Array([1]), { status: 200, headers: { 'content-type': 'image/png' } });
        },
        decode: async () => ({ width: 64, height: 64 }),
        encode: async () => new Blob([new Uint8Array([1])], { type: 'image/png' }),
      },
    );
    expect(tried).toEqual(['https://a.example/favicon.ico', 'https://b.example/favicon.ico']);
    expect(icon).toContain('data:image/png;base64,');
  });

  it('去重后最多尝试 5 个候选', async () => {
    const tried: string[] = [];
    const candidates = [
      'https://example.com/icon-0.png',
      'https://example.com/icon-0.png',
      ...Array.from({ length: 7 }, (_, i) => `https://example.com/icon-${i + 1}.png`),
    ];
    const icon = await captureBestSiteIcon(candidates, {
      fetch: async (url) => {
        tried.push(String(url));
        return new Response('nope', { status: 404 });
      },
    });
    expect(icon).toBeNull();
    expect(tried).toEqual([
      'https://example.com/icon-0.png',
      'https://example.com/icon-1.png',
      'https://example.com/icon-2.png',
      'https://example.com/icon-3.png',
      'https://example.com/icon-4.png',
    ]);
  });

  it('开始下一个候选前总时限超过 10s 就不再尝试', async () => {
    let clock = 0;
    const tried: string[] = [];
    const icon = await captureBestSiteIcon(
      ['https://example.com/a.ico', 'https://example.com/b.ico', 'https://example.com/c.ico'],
      {
        now: () => clock,
        fetch: async (url) => {
          tried.push(String(url));
          clock += 6_000;
          return new Response('nope', { status: 404 });
        },
      },
    );
    expect(icon).toBeNull();
    expect(tried).toEqual(['https://example.com/a.ico', 'https://example.com/b.ico']);
  });

  it('同源候选带凭据，跨源候选（含第三方 favIconUrl）不带凭据', async () => {
    const pageUrl = 'https://www.example.com/post/1';
    const seen: Array<{ url: string; credentials: RequestCredentials | undefined }> = [];
    const icon = await captureBestSiteIcon(
      [
        'https://www.example.com/page-icon.png',
        'https://cdn.example.com/icon.png',
        'https://favicons.thirdparty.example/x.ico',
        defaultSiteIconUrl(pageUrl),
      ],
      {
        fetch: async (url, init) => {
          seen.push({ url: String(url), credentials: init?.credentials });
          return new Response('nope', { status: 404 });
        },
      },
      pageUrl,
    );
    expect(icon).toBeNull();
    expect(seen).toEqual([
      { url: 'https://www.example.com/page-icon.png', credentials: 'include' },
      { url: 'https://cdn.example.com/icon.png', credentials: 'omit' },
      { url: 'https://favicons.thirdparty.example/x.ico', credentials: 'omit' },
      { url: 'https://www.example.com/favicon.ico', credentials: 'include' },
    ]);
  });
});
