import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { startMockBridge, type MockBridge } from './mock-bridge.mjs';
import { pairBridge, probeBridge, sendVideoCapture, sendVideoSession } from '../src/lib/bridge';
import { installMenus, menuSpecs, videoCaptureEnabled, MENU_SAVE_VIDEO } from '../src/lib/menus';
import type { MenuSpec } from '../src/lib/menus';
import {
  MAX_COOKIE_HEADER_BYTES,
  MAX_SESSION_COOKIES,
  MAX_SESSION_COOKIES_BYTES,
  PLATFORM_AUTH_COOKIE_NAMES,
  PLATFORM_COOKIE_DOMAINS,
  buildCookieHeader,
  buildPrioritizedCookieHeader,
  buildStructuredCookies,
  buildVideoPayload,
  checkVideoPayloadSize,
  collectPlatformCookies,
  isHttpUrl,
  MAX_VIDEO_BYTES,
  platformFromUrl,
} from '../src/lib/video';
import type { VideoCapturePayload } from '../src/lib/types';

function fakeMenus() {
  const created: MenuSpec[] = [];
  let removed = 0;
  const chromeApi = {
    removeAll(callback: () => void) {
      removed += 1;
      callback();
    },
    create(spec: MenuSpec) {
      created.push(spec);
    },
  };
  return { created, removed: () => removed, chromeApi };
}

describe('平台判别', () => {
  it('识别 X / 微博 / 小红书及其子域，其余归 generic', () => {
    expect(platformFromUrl('https://x.com/alice/status/1')).toBe('x');
    expect(platformFromUrl('https://mobile.twitter.com/alice')).toBe('x');
    expect(platformFromUrl('https://m.weibo.com/1/abc')).toBe('weibo');
    expect(platformFromUrl('https://www.xiaohongshu.com/explore/abc')).toBe('xiaohongshu');
    expect(platformFromUrl('https://xhslink.com/a/xyz')).toBe('xiaohongshu');
    expect(platformFromUrl('https://b23.tv/abc123')).toBe('bilibili');
    expect(platformFromUrl('https://www.bilibili.com/video/BV1xx411c7mD')).toBe('bilibili');
    expect(platformFromUrl('https://example.com/video')).toBe('generic');
    // 相似域名不能被误判成平台（后缀必须是完整域名段）。
    expect(platformFromUrl('https://notx.com/a')).toBe('generic');
    expect(platformFromUrl('https://x.com.evil.test/a')).toBe('generic');
    expect(platformFromUrl('not a url')).toBe('generic');
  });
});

describe('视频载荷构建', () => {
  it('blob:/data: 直链与封面一律丢弃，http(s) 保留', () => {
    const dropped = buildVideoPayload({
      pageUrl: 'https://x.com/alice/status/1',
      mediaUrl: 'blob:https://x.com/123',
      poster: 'data:image/png;base64,AAAA',
      title: '示例',
      platform: 'x',
      capturedAt: new Date('2026-12-12T20:00:00Z'),
    });
    expect(dropped).toEqual({
      page_url: 'https://x.com/alice/status/1',
      title: '示例',
      platform: 'x',
      captured_at: '2026-12-12T20:00:00.000Z',
    });
    expect(dropped.media_url).toBeUndefined();
    expect(dropped.poster).toBeUndefined();

    const kept = buildVideoPayload({
      pageUrl: 'https://www.xiaohongshu.com/explore/abc',
      mediaUrl: ' https://sns-video.example.com/v.mp4 ',
      poster: 'https://sns-img.example.com/p.jpg',
      title: '',
      platform: 'xiaohongshu',
    });
    expect(kept.media_url).toBe('https://sns-video.example.com/v.mp4');
    expect(kept.poster).toBe('https://sns-img.example.com/p.jpg');
    // 标题为空时退回站点名，便于桌面端列表识别。
    expect(kept.title).toBe('www.xiaohongshu.com');
    expect(typeof kept.captured_at).toBe('string');

    const noteId = '6b2a736d000000000902d745';
    const clean = `https://www.xiaohongshu.com/explore/${noteId}`;
    const privatePayload = buildVideoPayload({
      pageUrl: `${clean}?xsec_token=SECRET&xsec_source=pc_feed&utm_source=share`,
      privateUrl: `${clean}?xsec_token=SECRET&xsec_source=pc_feed&share_from_user_hidden=true`,
      title: '小红书视频',
      platform: 'xiaohongshu',
    });
    expect(privatePayload.page_url).toBe(clean);
    expect(privatePayload.page_url).not.toContain('xsec_token');
    expect(privatePayload.private_url).toBe(`${clean}?xsec_token=SECRET`);
    expect(privatePayload.private_url).not.toContain('xsec_source');
    expect(privatePayload.private_url).not.toContain('utm_source');
    const plainPayload = buildVideoPayload({
      pageUrl: `${clean}?xsec_token=SECRET`,
      title: '无私有入参',
      platform: 'xiaohongshu',
    });
    expect(plainPayload.page_url).toBe(clean);
    expect(plainPayload.private_url).toBe(`${clean}?xsec_token=SECRET`);
  });

  it('isHttpUrl 只认 http/https', () => {
    expect(isHttpUrl('https://a.b/c')).toBe(true);
    expect(isHttpUrl('HTTP://a.b')).toBe(true);
    expect(isHttpUrl('blob:https://a.b/c')).toBe(false);
    expect(isHttpUrl('data:video/mp4;base64,AA')).toBe(false);
    expect(isHttpUrl(undefined)).toBe(false);
  });

  it('超过 16KB 的元数据本地就被拦下', () => {
    const payload = buildVideoPayload({
      pageUrl: 'https://x.com/a/status/1',
      title: 'x'.repeat(MAX_VIDEO_BYTES + 1024),
      platform: 'x',
    });
    expect(checkVideoPayloadSize(payload)).toContain('16KB');
    const small = buildVideoPayload({ pageUrl: 'https://x.com/a/status/1', title: 'ok', platform: 'x' });
    expect(checkVideoPayloadSize(small)).toBeNull();
  });
});

describe('Cookie header 组装', () => {
  it('拼接 name=value、跳过空名、整体限长', () => {
    expect(buildCookieHeader([
      { name: 'a', value: '1' },
      { name: '', value: 'x' },
      { name: 'b', value: '2' },
    ])).toBe('a=1; b=2');
    expect(buildCookieHeader([{ name: 'a', value: '' }])).toBe('a=');
    const big = buildCookieHeader([
      { name: 'k1', value: 'v'.repeat(6 * 1024) },
      { name: 'k2', value: 'v'.repeat(6 * 1024) },
    ]);
    expect(new TextEncoder().encode(big).byteLength).toBeLessThanOrEqual(8 * 1024);
    expect(big.startsWith('k1=')).toBe(true);
    expect(big.includes('k2=')).toBe(false);
  });

  it('Cookie 名值里的 CR / LF / NUL 被剔除，不能污染 header', () => {
    expect(
      buildCookieHeader([{ name: 'a\r\nInjected', value: 'x\ny\0z' }]),
    ).toBe('aInjected=xyz');
  });
});

describe('能力位门控右键菜单', () => {
  it('视频与普通页面统一使用剪藏网页菜单', async () => {
    const videoMock = await startMockBridge({ code: '123456' });
    try {
      const { chromeApi, created } = fakeMenus();
      const enabled = await installMenus(chromeApi, () => probeBridge([videoMock.port]));
      expect(enabled).toBe(true);
      const video = created.find((spec) => spec.id === MENU_SAVE_VIDEO);
      expect(video).toBeUndefined();
      expect(created.find((spec) => spec.id === 'fullfold-save-article')?.contexts).toEqual(['page', 'video']);
      expect(created.map((spec) => spec.id)).toEqual([
        'fullfold-save-image',
        'fullfold-save-article',
        'fullfold-save-selection',
      ]);
    } finally {
      await videoMock.close();
    }
  });

  it('能力位关闭或桌面端未运行时只保留存图 / 存文章', async () => {
    const noVideoMock = await startMockBridge({ code: '123456', videoCapture: false });
    try {
      const { chromeApi, created } = fakeMenus();
      const probe = await probeBridge([noVideoMock.port]);
      expect(probe.ok && videoCaptureEnabled(probe.health)).toBe(false);
      const enabled = await installMenus(chromeApi, () => probeBridge([noVideoMock.port]));
      expect(enabled).toBe(false);
      expect(created.some((spec) => spec.id === MENU_SAVE_VIDEO)).toBe(false);
      expect(created).toHaveLength(3);
    } finally {
      await noVideoMock.close();
    }

    const { chromeApi, created } = fakeMenus();
    const enabled = await installMenus(chromeApi, () => probeBridge([47998]));
    expect(enabled).toBe(false);
    expect(created.some((spec) => spec.id === MENU_SAVE_VIDEO)).toBe(false);
    expect(menuSpecs(false)).toHaveLength(3);
    expect(menuSpecs(false).some((spec) => spec.id === 'fullfold-save-selection')).toBe(true);
  });
});

describe('视频端点（对 mock 桥）', () => {
  let bridge: MockBridge;
  let token = '';

  beforeAll(async () => {
    bridge = await startMockBridge({ code: '123456', library: 'lib-video' });
    const pair = await pairBridge(bridge.port, '123456');
    if (!pair.ok) throw new Error(`测试前置配对失败：${pair.message}`);
    token = pair.token;
  });

  afterAll(async () => {
    await bridge.close();
  });

  it('合法元数据 → 202 job_id；小红书附带 need_session', async () => {
    const payload = buildVideoPayload({
      pageUrl: 'https://www.xiaohongshu.com/explore/abc',
      mediaUrl: 'https://sns-video.example.com/v.mp4',
      poster: 'https://sns-img.example.com/p.jpg',
      title: '小红书示例',
      platform: 'xiaohongshu',
      capturedAt: new Date('2026-12-12T20:00:00Z'),
    });
    const result = await sendVideoCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.jobId).toMatch(/^mock-vjob-\d+$/);
    expect(result.needSession).toBe('xiaohongshu');

    const record = bridge.videoCaptures.at(-1);
    expect(record).toBeDefined();
    expect(record!.body).toEqual(payload);
    // 载荷里绝不能出现视频字节字段。
    expect(JSON.stringify(record!.body)).not.toContain('data_base64');
  });

  it('普通网页平台不要求登录态', async () => {
    const payload = buildVideoPayload({
      pageUrl: 'https://example.com/post/1',
      title: '示例',
      platform: 'generic',
    });
    const result = await sendVideoCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.needSession).toBeNull();
  });

  it('blob:/data: 直链被服务端拒绝（400 bad_media_url）', async () => {
    const payload = buildVideoPayload({
      pageUrl: 'https://x.com/alice/status/1',
      title: '示例',
      platform: 'x',
    }) as VideoCapturePayload & { media_url?: string };
    payload.media_url = 'blob:https://x.com/123';
    const result = await sendVideoCapture(bridge.port, token, payload);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('bad_request');
    expect(result.httpStatus).toBe(400);
  });

  it('超过 16KB 的请求体被拒绝（413）', async () => {
    const payload: VideoCapturePayload = {
      page_url: 'https://x.com/alice/status/1',
      title: 'x'.repeat(MAX_VIDEO_BYTES + 1024),
      platform: 'x',
      captured_at: new Date().toISOString(),
    };
    const result = await sendVideoCapture(bridge.port, token, payload);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('payload_too_large');
    expect(result.httpStatus).toBe(413);
  });

  it('未配对令牌 → 401 unauthorized', async () => {
    const payload = buildVideoPayload({ pageUrl: 'https://x.com/a/status/1', title: 't', platform: 'x' });
    const result = await sendVideoCapture(bridge.port, 'deadbeef', payload);
    expect(result.ok).toBe(false);
    if (result.ok) return;
    expect(result.code).toBe('unauthorized');
  });

  it('会话端点 204、不回显；服务端只留平台与字节数，不记录 Cookie 内容', async () => {
    const secret = 'web_session=SECRET123; a1=SECRET456';
    const result = await sendVideoSession(bridge.port, token, {
      platform: 'xiaohongshu',
      cookie_header: secret,
      expires_at: new Date(Date.now() + 60_000).toISOString(),
    });
    expect(result.ok).toBe(true);

    // 直接看原始响应：必须是 204 且响应体为空、不含任何 Cookie 内容。
    const raw = await fetch(`http://127.0.0.1:${bridge.port}/v1/video/session-cookies`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
      body: JSON.stringify({
        platform: 'xiaohongshu',
        cookie_header: secret,
        expires_at: new Date(Date.now() + 60_000).toISOString(),
      }),
    });
    expect(raw.status).toBe(204);
    expect(await raw.text()).toBe('');

    expect(bridge.sessionRequests.length).toBeGreaterThanOrEqual(1);
    const recorded = bridge.sessionRequests.at(-1)!;
    expect(recorded).toEqual({ platform: 'xiaohongshu', bytes: new TextEncoder().encode(secret).byteLength });
    expect(JSON.stringify(bridge.sessionRequests)).not.toContain('SECRET');
  });

  it('会话端点拒绝其它平台与换行注入', async () => {
    const other = await sendVideoSession(bridge.port, token, {
      platform: 'weibo' as unknown as 'xiaohongshu',
      cookie_header: 'a=1',
      expires_at: new Date().toISOString(),
    });
    expect(other.ok).toBe(false);
    if (other.ok) return;
    expect(other.code).toBe('bad_request');

    const injected = await sendVideoSession(bridge.port, token, {
      platform: 'xiaohongshu',
      cookie_header: 'a=1\r\nSet-Cookie: evil=1',
      expires_at: new Date().toISOString(),
    });
    expect(injected.ok).toBe(false);
  });
});

describe('结构化 Cookie（契约 #78）', () => {
  it('按平台主域族采集：X / 微博 / 小红书 / B 站各自的域名集合固定', () => {
    expect(PLATFORM_COOKIE_DOMAINS.x).toEqual(['x.com', 'twitter.com']);
    expect(PLATFORM_COOKIE_DOMAINS.bilibili).toEqual(['bilibili.com']);
    expect(PLATFORM_COOKIE_DOMAINS.xiaohongshu).toEqual(['xiaohongshu.com']);
    expect(PLATFORM_COOKIE_DOMAINS.weibo).toEqual(['weibo.com', 'weibo.cn']);
    expect(PLATFORM_COOKIE_DOMAINS.generic).toEqual([]);
    // 白名单覆盖各平台最关键的登录态。
    expect(PLATFORM_AUTH_COOKIE_NAMES.x).toContain('auth_token');
    expect(PLATFORM_AUTH_COOKIE_NAMES.bilibili).toContain('SESSDATA');
    expect(PLATFORM_AUTH_COOKIE_NAMES.xiaohongshu).toContain('web_session');
    expect(PLATFORM_AUTH_COOKIE_NAMES.weibo).toContain('SUB');
  });

  it('Cookie header 白名单优先：超长列表也绝不把核心登录态截掉', () => {
    const filler = Array.from({ length: 400 }, (_, index) => ({
      name: `filler_${index}`,
      value: 'x'.repeat(120),
      domain: 'x.com',
      path: '/',
    }));
    const cookies = [
      ...filler,
      { name: 'ct0', value: 'csrf-token', domain: '.x.com', path: '/' },
      { name: 'auth_token', value: 'login-token', domain: '.x.com', path: '/' },
    ];
    const header = buildPrioritizedCookieHeader(cookies, 'x');
    expect(header.startsWith('auth_token=login-token; ct0=csrf-token')).toBe(true);
    expect(new TextEncoder().encode(header).byteLength).toBeLessThanOrEqual(MAX_COOKIE_HEADER_BYTES);
  });

  it('结构化清单：去重、白名单优先、最多 128 条且序列化 ≤ 56 KiB', () => {
    const filler = Array.from({ length: 300 }, (_, index) => ({
      name: `filler_${index}`,
      value: 'y'.repeat(300),
      domain: '.bilibili.com',
      path: '/',
      secure: true,
    }));
    const cookies = [
      ...filler,
      { name: 'SESSDATA', value: 'session', domain: '.bilibili.com', path: '/', secure: true, hostOnly: false, expirationDate: 1893456000 },
      // 同一 Cookie 重复下发只保留一条。
      { name: 'SESSDATA', value: 'session', domain: '.bilibili.com', path: '/', secure: true },
      { name: 'bili_jct', value: 'csrf', domain: '.bilibili.com', path: '/', secure: true },
    ];
    const structured = buildStructuredCookies(cookies, 'bilibili');
    expect(structured[0]).toEqual({
      domain: '.bilibili.com',
      host_only: false,
      path: '/',
      secure: true,
      expiration_date: 1893456000,
      name: 'SESSDATA',
      value: 'session',
    });
    expect(structured[1]?.name).toBe('bili_jct');
    expect(structured.length).toBeLessThanOrEqual(MAX_SESSION_COOKIES);
    expect(JSON.stringify(structured).length).toBeLessThanOrEqual(MAX_SESSION_COOKIES_BYTES);
    expect(structured.filter((cookie) => cookie.name === 'SESSDATA')).toHaveLength(1);
  });

  it('结构化清单同样不因超大普通 Cookie 挤掉白名单', () => {
    const huge = Array.from({ length: 128 }, (_, index) => ({
      name: `junk_${index}`,
      value: 'z'.repeat(2000),
      domain: '.weibo.com',
      path: '/',
    }));
    const structured = buildStructuredCookies(
      [...huge, { name: 'SUB', value: 'weibo-session', domain: '.weibo.com', path: '/' }],
      'weibo',
    );
    expect(structured[0]?.name).toBe('SUB');
  });

  it('限额按 UTF-8 字节计算：中文值不会被 .length 低估后超限', () => {
    const cookies = Array.from({ length: MAX_SESSION_COOKIES }, (_, index) => ({
      name: `k${index}`,
      // 200 个汉字：UTF-8 600 字节，UTF-16 length 只有 200。
      value: '中'.repeat(200),
      domain: '.bilibili.com',
      path: '/',
      secure: true,
    }));
    const structured = buildStructuredCookies(cookies, 'bilibili');
    const bytes = new TextEncoder().encode(JSON.stringify(structured)).byteLength;
    // 旧实现按 .length 累计，会把 128 条全装进来，实际序列化超过 56 KiB。
    expect(bytes).toBeLessThanOrEqual(MAX_SESSION_COOKIES_BYTES);
    expect(structured.length).toBeLessThan(MAX_SESSION_COOKIES);
  });

  it('结构化 Cookie 的 name / value / domain 同样剔除 CR / LF / NUL', () => {
    const structured = buildStructuredCookies(
      [{ name: 'SESS\r\nDATA', value: 'to\0ken\n', domain: '.bili\nbili.com', path: '/' }],
      'bilibili',
    );
    expect(structured[0]?.name).toBe('SESSDATA');
    expect(structured[0]?.value).toBe('token');
    expect(structured[0]?.domain).toBe('.bilibili.com');
  });
});

describe('按平台主域族采集 Cookie', () => {
  it('X 同时查 x.com 与 twitter.com；generic 退回页面 URL', async () => {
    const calls: unknown[] = [];
    vi.stubGlobal('chrome', {
      cookies: {
        getAll: async (filter: unknown) => {
          calls.push(filter);
          return [{ name: 'auth_token', value: 'x', domain: '.x.com', path: '/' }];
        },
      },
    });
    try {
      const cookies = await collectPlatformCookies('x', 'https://x.com/alice/status/1');
      expect(calls).toEqual([{ domain: 'x.com' }, { domain: 'twitter.com' }]);
      expect(cookies).toHaveLength(2);
      calls.length = 0;
      await collectPlatformCookies('generic', 'https://example.com/post');
      expect(calls).toEqual([{ url: 'https://example.com/post' }]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('缺少 cookies 权限时安静返回空数组', async () => {
    vi.stubGlobal('chrome', {});
    try {
      expect(await collectPlatformCookies('weibo', 'https://weibo.com/1/abc')).toEqual([]);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
