// @vitest-environment jsdom
// @vitest-environment-options {"url": "http://127.0.0.1:54462/multi-clear.html"}
import { afterEach, describe, expect, it } from 'vitest';
import { showVideoCookieConsent, videoCookieConsentCopy, type VideoCookieConsentCopy } from '../src/lib/video';

function serializeForInjection(): (copy: VideoCookieConsentCopy) => Promise<boolean> {
  return new Function(`return (${showVideoCookieConsent.toString()})`)() as (
    copy: VideoCookieConsentCopy,
  ) => Promise<boolean>;
}

afterEach(() => {
  document.getElementById('fullfold-video-consent')?.remove();
});

describe('跨站来源不授予视频登录态', () => {
  it('自建站经跨站链接指向 x.com：序列化注入函数不弹窗并拒绝', async () => {
    const inject = serializeForInjection();
    const copy = videoCookieConsentCopy('https://x.com/alice/status/2222222222222222222', 'x');
    await expect(inject(copy)).resolves.toBe(false);
    expect(document.getElementById('fullfold-video-consent')).toBeNull();
  });

  it('普通平台/未知域名同样不展示登录态确认框', async () => {
    const inject = serializeForInjection();
    const generic = videoCookieConsentCopy('http://127.0.0.1:54462/page.html', 'generic');
    expect(generic.allowedHosts).toEqual([]);
    await expect(inject(generic)).resolves.toBe(false);
    expect(document.getElementById('fullfold-video-consent')).toBeNull();
  });
});
