// @vitest-environment jsdom
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';

const root = existsSync(resolve(process.cwd(), 'public/_locales'))
  ? process.cwd()
  : resolve(process.cwd(), 'extension');
const zh = JSON.parse(readFileSync(resolve(root, 'public/_locales/zh_CN/messages.json'), 'utf8')) as Record<
  string,
  { message: string }
>;
const en = JSON.parse(readFileSync(resolve(root, 'public/_locales/en/messages.json'), 'utf8')) as Record<
  string,
  { message: string }
>;

function sourceFiles(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) sourceFiles(path, out);
    else if (entry.name.endsWith('.ts')) out.push(path);
  }
  return out;
}

function unescapeKey(raw: string): string {
  return raw
    .replace(/\\n/g, '\n')
    .replace(/\\r/g, '\r')
    .replace(/\\t/g, '\t')
    .replace(/\\'/g, "'")
    .replace(/\\"/g, '"')
    .replace(/\\\\/g, '\\');
}

function usedKeys(): string[] {
  const keys = new Set<string>();
  const re = /(?<![\w$.])(?:t|tf)\(\s*'((?:[^'\\]|\\.)*)'/g;
  for (const file of sourceFiles(resolve(root, 'src'))) {
    if (file.endsWith('i18n.ts')) continue;
    const text = readFileSync(file, 'utf8');
    for (const match of text.matchAll(re)) keys.add(unescapeKey(match[1]!));
  }
  return [...keys];
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  document.body.innerHTML = '';
});

describe('扩展国际化：_locales 文案与代码调用对齐', () => {
  it('中英文消息键 1:1 对齐，且所有消息非空、英文无中文残留', () => {
    expect(Object.keys(zh).sort()).toEqual(Object.keys(en).sort());
    for (const key of Object.keys(zh)) {
      expect(zh[key]!.message.trim().length).toBeGreaterThan(0);
      expect(en[key]!.message.trim().length).toBeGreaterThan(0);
      expect(en[key]!.message, `英文译文仍有中文：${key}`).not.toMatch(/[一-鿿]/);
    }
  });

  it('源码里 t()/tf() 用到的每条中文源文案都在中英词典中', () => {
    const zhMessages = new Set(Object.values(zh).map((entry) => entry.message));
    const enByZh = new Map<string, string>();
    for (const [key, entry] of Object.entries(zh)) enByZh.set(entry.message, en[key]!.message);
    const missing: string[] = [];
    for (const key of usedKeys()) {
      if (!zhMessages.has(key)) missing.push(key);
      else if (!enByZh.get(key)?.trim()) missing.push(key);
    }
    expect(missing).toEqual([]);
    expect(usedKeys().length).toBeGreaterThan(300);
  });

  it('商店 manifest 的 appName / appDesc 严格满足字符上限', () => {
    for (const [locale, table] of [
      ['zh_CN', zh],
      ['en', en],
    ] as const) {
      const appName = table.appName?.message ?? '';
      const appDesc = table.appDesc?.message ?? '';
      expect(appName.length, `${locale} appName 过长：${appName.length}`).toBeLessThanOrEqual(45);
      expect(appDesc.length, `${locale} appDesc 过长：${appDesc.length}`).toBeLessThanOrEqual(132);
    }
    expect(en.appDesc!.message.length).toBeLessThanOrEqual(125);
  });

  it('manifest 的 name/description/动作/命令/右键菜单走 __MSG_*__ 或本地化文案', () => {
    const manifest = JSON.parse(
      readFileSync(resolve(root, 'public/manifest.json'), 'utf8'),
    ) as {
      default_locale?: string;
      name?: string;
      description?: string;
      action?: { default_title?: string };
      commands?: Record<string, { description?: string }>;
    };
    expect(manifest.default_locale).toBe('zh_CN');
    expect(manifest.name).toBe('__MSG_appName__');
    expect(manifest.description).toBe('__MSG_appDesc__');
    expect(manifest.action?.default_title).toBe('__MSG_actionTitle__');
    expect(manifest.commands?.['save-article']?.description).toBe('__MSG_cmdSaveArticle__');
    for (const key of ['appName', 'appDesc', 'actionTitle', 'cmdSaveArticle', 'menuSaveImage', 'menuSaveArticle']) {
      expect(zh[key]?.message).toBeTruthy();
      expect(en[key]?.message).toBeTruthy();
    }
  });
});

describe('扩展国际化：自动探测与运行时切换', () => {
  it('读取 chrome.i18n.getUILanguage：zh 开头中文，其余英文；缺失时回退中文', async () => {
    vi.stubGlobal('chrome', { i18n: { getUILanguage: () => 'en-US' } });
    const first = await import('../src/lib/i18n');
    expect(first.detectLang()).toBe('en');
    first.setLang('en');
    expect(first.t('剪藏网页')).toBe('Clip page');

    vi.resetModules();
    vi.stubGlobal('chrome', { i18n: { getUILanguage: () => 'zh-CN' } });
    const second = await import('../src/lib/i18n');
    expect(second.detectLang()).toBe('zh');

    vi.resetModules();
    vi.stubGlobal('chrome', {});
    const third = await import('../src/lib/i18n');
    expect(third.detectLang()).toBe('zh');
    expect(third.t('剪藏网页')).toBe('剪藏网页');
  });

  it('tf 按位置替换占位符，未知文案回退中文源文案', async () => {
    const mod = await import('../src/lib/i18n');
    mod.setLang('en');
    expect(mod.tf('已选 {0} / {1}', 2, 6)).toBe('2 / 6 selected');
    expect(mod.t('不存在的文案')).toBe('不存在的文案');
    mod.setLang('zh');
    expect(mod.tf('已选 {0} / {1}', 2, 6)).toBe('已选 2 / 6');
  });

  it('英文版弹窗静态文案与动态文案均为英文，底栏主按钮仍固定在 footer', async () => {
    document.body.innerHTML = readFileSync(resolve(root, 'popup.html'), 'utf8')
      .match(/<body>([\s\S]*?)<\/body>/)![1]!
      .replace(/<script[\s\S]*?<\/script>/g, '');
    const noopEvent = { addListener: () => undefined };
    vi.stubGlobal('chrome', {
      i18n: { getUILanguage: () => 'en-US' },
      tabs: {
        query: async () => [{ id: 1, url: 'https://example.com/post', title: 'Example' }],
      },
      storage: { local: { get: async () => ({}), set: async () => undefined } },
      scripting: { executeScript: async () => [{ result: null }] },
      runtime: {
        getURL: (path: string) => path,
        getManifest: () => ({ version: '0.2.7' }),
        onMessage: noopEvent,
        sendMessage: async () => undefined,
      },
    });
    vi.stubGlobal('fetch', async () => {
      throw new TypeError('Failed to fetch');
    });
    vi.resetModules();
    await import('../src/popup/main');
    await vi.waitFor(
      () => expect(document.getElementById('recheck-btn')?.dataset.conn).toBe('not_running'),
      { timeout: 4000 },
    );
    expect(document.getElementById('save-article-label')?.textContent).toBe('Clip current page');
    expect(document.getElementById('open-gallery')?.textContent).toContain('Pick HD images on this page');
    expect(document.getElementById('shot-region')?.textContent).toContain('Region screenshot');
    expect(document.getElementById('drag-save-toggle')?.getAttribute('aria-label')).toBe(
      'Drag to save / Alt+right-click',
    );
    expect(document.getElementById('pair-title')?.textContent).toBe('Found running Fullfold');
    expect(document.querySelector('footer.foot')?.contains(document.getElementById('save-article-btn'))).toBe(true);
    expect(document.documentElement.lang).toBe('en');
  });
});

