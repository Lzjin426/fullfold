// @vitest-environment jsdom
// @vitest-environment-options {"url": "https://x.com/alice/status/1"}
import { afterEach, describe, expect, it } from 'vitest';
import { setLang } from '../src/lib/i18n';
import {
  platformDomains,
  samePlatformVideoSource,
  showVideoCookieConsent,
  videoCookieConsentCopy,
  type VideoCookieConsentCopy,
} from '../src/lib/video';

/** 模拟 chrome.scripting.executeScript 的序列化注入：脱离模块作用域，没有 t 等闭包。 */
function serializeForInjection(): (copy: VideoCookieConsentCopy) => Promise<boolean> {
  return new Function(`return (${showVideoCookieConsent.toString()})`)() as (
    copy: VideoCookieConsentCopy,
  ) => Promise<boolean>;
}

const consentHost = (): HTMLElement | null => document.getElementById('fullfold-video-consent');

afterEach(() => {
  document.getElementById('fullfold-video-consent')?.remove();
  setLang('zh');
});

describe('视频登录态来源一致性（单平台域名族）', () => {
  it('只认可同属该平台可信域名的标签页与来源页', () => {
    expect(samePlatformVideoSource('https://x.com/home', 'https://x.com/alice/status/1', 'x')).toBe(true);
    expect(samePlatformVideoSource('https://mobile.x.com/home', 'https://twitter.com/alice/status/1', 'x')).toBe(true);
    expect(samePlatformVideoSource('https://example.com/page', 'https://x.com/alice/status/1', 'x')).toBe(false);
    expect(samePlatformVideoSource('https://x.com/home', 'https://example.com/status/1', 'x')).toBe(false);
    expect(samePlatformVideoSource('https://x.com.evil.example/a', 'https://x.com/alice/status/1', 'x')).toBe(false);
    expect(samePlatformVideoSource('ftp://x.com/a', 'https://x.com/alice/status/1', 'x')).toBe(false);
    expect(samePlatformVideoSource(undefined, 'https://x.com/alice/status/1', 'x')).toBe(false);
    expect(samePlatformVideoSource('https://x.com/home', 'https://x.com/alice/status/1', 'generic')).toBe(false);
    expect(platformDomains('x')).toEqual(['x.com', 'twitter.com']);
  });
});

describe('视频登录态确认框：扩展侧翻译 + 注入函数自包含', () => {
  it('序列化后的注入函数在无模块闭包环境可用：中文同意/取消/Esc', async () => {
    setLang('zh');
    const inject = serializeForInjection();
    const copy = videoCookieConsentCopy('https://x.com/alice/status/1', 'x');

    const pending = inject(copy);
    const host = consentHost();
    expect(host).not.toBeNull();
    const root = host!.shadowRoot!;
    expect(root.querySelector('.ff-title')?.textContent).toBe('把当前网站的登录状态借给 Fullfold？');
    expect(root.querySelector('[data-action="agree"]')?.textContent).toBe('同意并继续');
    expect(root.querySelector('[data-action="cancel"]')?.textContent).toBe('取消');
    (root.querySelector('[data-action="agree"]') as HTMLElement).click();
    await expect(pending).resolves.toBe(true);
    expect(consentHost()).toBeNull();

    const cancelled = inject(copy);
    (consentHost()!.shadowRoot!.querySelector('[data-action="cancel"]') as HTMLElement).click();
    await expect(cancelled).resolves.toBe(false);

    const escaped = inject(copy);
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await expect(escaped).resolves.toBe(false);
  });

  it('英文文案在扩展侧完成翻译并原样传给注入函数', async () => {
    setLang('en');
    const copy = videoCookieConsentCopy('https://x.com/alice/status/1', 'x');
    expect(copy.title).toBe('Lend this site’s sign-in session to Fullfold?');
    expect(copy.cancel).toBe('Cancel');
    expect(copy.agree).toBe('Agree & continue');
    expect(copy.body).toContain('cookies, handed once');
    expect(copy.body).not.toMatch(/[一-鿿]/);

    const inject = serializeForInjection();
    const pending = inject(copy);
    const root = consentHost()!.shadowRoot!;
    expect(root.querySelector('.ff-title')?.textContent).toBe(copy.title);
    expect(root.querySelector('.ff-body')?.textContent).toBe(copy.body);
    expect(root.querySelector('[data-action="agree"]')?.textContent).toBe('Agree & continue');
    (root.querySelector('[data-action="agree"]') as HTMLElement).click();
    await expect(pending).resolves.toBe(true);
  });

  it('来源页与当前页面域名不一致：注入函数直接拒绝且不展示确认框', async () => {
    const inject = serializeForInjection();
    const copy = { ...videoCookieConsentCopy('https://x.com/alice/status/1', 'x'), sourceUrl: 'https://evil.example/status/1' };
    await expect(inject(copy)).resolves.toBe(false);
    expect(consentHost()).toBeNull();
  });

  it('注入参数异常或缺失：安全返回 false，不渲染确认框', async () => {
    const inject = serializeForInjection();
    await expect(inject({} as VideoCookieConsentCopy)).resolves.toBe(false);
    expect(consentHost()).toBeNull();
  });
});
