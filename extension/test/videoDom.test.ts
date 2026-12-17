// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { collectPageVideo, showVideoCookieConsent, videoCookieConsentCopy } from '../src/lib/video';

const X_CONSENT = {
  ...videoCookieConsentCopy('https://x.com/alice/status/1', 'x'),
  sourceUrl: location.href,
  allowedHosts: [location.hostname],
};

const rect = (width: number, height: number): DOMRect =>
  ({
    width,
    height,
    top: 0,
    left: 0,
    right: width,
    bottom: height,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  }) as DOMRect;

beforeEach(() => {
  document.body.innerHTML = '';
  document.head.innerHTML = '';
  (window.Element.prototype as unknown as { getBoundingClientRect: () => DOMRect }).getBoundingClientRect =
    function (this: HTMLElement) {
      return rect(Number(this.dataset?.testWidth ?? 0), Number(this.dataset?.testHeight ?? 0));
    };
});

describe('collectPageVideo', () => {
  it('挑面积最大的 http(s) <video>，blob: 直链跳过', () => {
    document.body.innerHTML = `
      <video data-test-width="800" data-test-height="450" src="blob:https://x.com/123"></video>
      <video data-test-width="1200" data-test-height="675" src="https://video.example.com/a.mp4" poster="https://img.example.com/p.jpg"></video>
    `;
    const info = collectPageVideo();
    expect(info.mediaUrl).toBe('https://video.example.com/a.mp4');
    expect(info.poster).toBe('https://img.example.com/p.jpg');
    expect(info.pageUrl).toBe(location.href);
  });

  it('没有 http 直链时回退 og:video；封面回退 og:image', () => {
    document.body.innerHTML = `
      <video data-test-width="640" data-test-height="360" src="blob:https://weibo.com/1"></video>
    `;
    document.head.innerHTML = `
      <meta property="og:video" content="https://f.video.example.com/v.mp4">
      <meta property="og:image" content="https://f.img.example.com/cover.jpg">
    `;
    const info = collectPageVideo();
    expect(info.mediaUrl).toBe('https://f.video.example.com/v.mp4');
    expect(info.poster).toBe('https://f.img.example.com/cover.jpg');
  });

  it('页面没有任何视频时返回 null 字段（载荷可继续以页面为线索）', () => {
    document.body.innerHTML = '<p>没有视频</p>';
    const info = collectPageVideo();
    expect(info.mediaUrl).toBeNull();
    expect(info.poster).toBeNull();
  });
});

describe('一次性隐私说明弹窗', () => {
  const consentHost = (): HTMLElement | null => document.getElementById('fullfold-video-consent');

  it('点「同意并继续」resolve true 并移除弹窗', async () => {
    const pending = showVideoCookieConsent(X_CONSENT);
    const host = consentHost();
    expect(host).not.toBeNull();
    const agree = host!.shadowRoot?.querySelector('[data-action="agree"]') as HTMLElement | null;
    agree!.click();
    await expect(pending).resolves.toBe(true);
    expect(consentHost()).toBeNull();
  });

  it('点「取消」resolve false', async () => {
    const pending = showVideoCookieConsent(X_CONSENT);
    const cancel = consentHost()!.shadowRoot?.querySelector('[data-action="cancel"]') as HTMLElement | null;
    cancel!.click();
    await expect(pending).resolves.toBe(false);
    expect(consentHost()).toBeNull();
  });

  it('按 Esc 视为取消', async () => {
    const pending = showVideoCookieConsent(X_CONSENT);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await expect(pending).resolves.toBe(false);
    expect(consentHost()).toBeNull();
  });
});
