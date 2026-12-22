// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { buildSnapshotDocument } from '../src/lib/snapshot';

function loadHtml(html: string): Document {
  document.open();
  document.write(html);
  document.close();
  return document;
}

function parseSnapshot(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function snapshotCss(html: string): string {
  return parseSnapshot(html).querySelector('style[data-fullfold-snapshot]')?.textContent ?? '';
}

/** 去掉所有（含嵌套）的 `@media ... { ... }` 块，只留屏幕顶层规则。 */
function topLevelCss(css: string): string {
  let out = '';
  let i = 0;
  while (i < css.length) {
    if (/^@media\b/i.test(css.slice(i))) {
      const open = css.indexOf('{', i);
      if (open === -1) break;
      let depth = 0;
      let j = open;
      for (; j < css.length; j += 1) {
        if (css[j] === '{') depth += 1;
        else if (css[j] === '}') {
          depth -= 1;
          if (depth === 0) {
            j += 1;
            break;
          }
        }
      }
      i = j;
      continue;
    }
    out += css[i];
    i += 1;
  }
  return out;
}

interface FakeRule {
  type?: number;
  cssText?: string;
  media?: { mediaText: string };
  styleSheet?: CSSStyleSheet;
}

function fakeSheet(options: {
  href?: string;
  media?: string;
  disabled?: boolean;
  rules?: FakeRule[];
  ownerNode?: Element;
}): CSSStyleSheet {
  const rules = (options.rules ?? []).map((rule) => ({
    ...rule,
    type: rule.type ?? CSSRule.STYLE_RULE,
    cssText: rule.cssText ?? '',
  }));
  return {
    href: options.href ?? null,
    media: { mediaText: options.media ?? '' },
    disabled: options.disabled ?? false,
    ownerNode: options.ownerNode ?? null,
    cssRules: rules,
  } as unknown as CSSStyleSheet;
}

function fakeImportRule(media: string, styleSheet: CSSStyleSheet): CSSRule {
  return {
    type: CSSRule.IMPORT_RULE,
    cssText: `@import url("${styleSheet.href ?? ''}") ${media};`,
    media: { mediaText: media },
    styleSheet,
  } as unknown as CSSRule;
}

function overrideStyleSheets(doc: Document, sheets: CSSStyleSheet[]): void {
  Object.defineProperty(doc, 'styleSheets', { configurable: true, value: sheets });
}

describe('快照样式表媒体条件与禁用态', () => {
  afterEach(() => {
    delete (document as unknown as { styleSheets?: unknown }).styleSheets;
    document.head.innerHTML = '';
    document.body.innerHTML = '';
  });

  it('link media=print 的规则不裸合并到屏幕样式，保留在 @media print 内', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <style>.site{color:#123456}</style>
      <link rel="stylesheet" media="print" href="https://example.com/print.css">
      </head><body><p>正文</p></body></html>`);
    const siteSheet = Array.from(doc.styleSheets)[0];
    const printSheet = fakeSheet({
      href: 'https://example.com/print.css',
      media: 'print',
      rules: [{ cssText: 'body{width:640px}' }],
    });
    overrideStyleSheets(doc, [siteSheet, printSheet]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(topLevelCss(css)).toContain('.site');
    expect(topLevelCss(css)).not.toMatch(/width:\s*640px/);
    expect(css).toMatch(/@media print\s*\{\s*body\s*\{[^}]*width:\s*640px/);
    expect(snapshot.html).not.toContain('print.css');
    expect(snapshot.blockedStylesheets).toEqual([]);
  });

  it('style media=print 的规则不泄漏到屏幕且不重复残留', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <style>.site{color:#123456}</style>
      <style media="print">body{width:640px}</style>
      </head><body><p>正文</p></body></html>`);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(topLevelCss(css)).toContain('.site');
    expect(topLevelCss(css)).not.toMatch(/width:\s*640px/);
    expect(css).toMatch(/@media print\s*\{\s*body\s*\{[^}]*width:\s*640px/);
    // 合并后原始 <style media="print"> 已移除，规则只出现一次。
    expect(snapshot.html.match(/640px/g)?.length ?? 0).toBe(1);
  });

  it('sheet.disabled = true 的样式表被跳过，克隆节点原样保留且不误删合法内联样式', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <style id="off">.off{display:none}</style>
      <style id="on">.on{color:blue}</style>
      <link rel="stylesheet" href="https://example.com/off-link.css">
      </head><body><p>正文</p></body></html>`);
    const off = doc.getElementById('off') as HTMLStyleElement;
    off.sheet!.disabled = true;
    const onSheet = (doc.getElementById('on') as HTMLStyleElement).sheet!;
    const disabledLinkSheet = fakeSheet({
      href: 'https://example.com/off-link.css',
      disabled: true,
      rules: [{ cssText: '.off-link{display:none}' }],
    });
    overrideStyleSheets(doc, [off.sheet!, onSheet, disabledLinkSheet]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(css).toContain('.on');
    expect(css).not.toContain('.off');
    expect(css).not.toContain('.off-link');
    expect(snapshot.blockedStylesheets).toEqual([]);

    const parsed = parseSnapshot(snapshot.html);
    const keptOff = parsed.querySelector('style#off');
    expect(keptOff).not.toBeNull();
    expect(keptOff?.textContent).toContain('.off');
    expect(parsed.querySelector('style#on')).toBeNull();
    const keptLink = parsed.querySelector('link[href="https://example.com/off-link.css"]');
    expect(keptLink).not.toBeNull();
  });

  it('@import 的 print 媒体条件保留，不与屏幕规则裸合并', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <link rel="stylesheet" href="https://example.com/main.css">
      </head><body><p>正文</p></body></html>`);
    const imported = fakeSheet({
      href: 'https://example.com/print.css',
      rules: [{ cssText: 'body{width:640px}' }],
    });
    const main = fakeSheet({
      href: 'https://example.com/main.css',
      rules: [fakeImportRule('print', imported), { cssText: '.screen{color:green}' }],
    });
    overrideStyleSheets(doc, [main]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(topLevelCss(css)).toContain('.screen');
    expect(topLevelCss(css)).not.toMatch(/width:\s*640px/);
    expect(css).toMatch(/@media print\s*\{\s*body\s*\{[^}]*width:\s*640px/);
  });

  it('@import 规则媒体与导入样式表自身 media 同时保留为嵌套条件', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <link rel="stylesheet" href="https://example.com/main.css">
      </head><body><p>正文</p></body></html>`);
    const imported = fakeSheet({
      href: 'https://example.com/narrow.css',
      media: '(max-width: 500px)',
      rules: [{ cssText: '.nested{color:red}' }],
    });
    const main = fakeSheet({
      href: 'https://example.com/main.css',
      rules: [fakeImportRule('screen and (min-width: 700px)', imported)],
    });
    overrideStyleSheets(doc, [main]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(topLevelCss(css)).not.toContain('.nested');
    expect(css).toMatch(
      /@media screen and \(min-width: 700px\)\s*\{\s*@media \(max-width: 500px\)\s*\{[^}]*\.nested/,
    );
  });

  it('条件媒体查询按 @media 包裹；all/空/screen 仍直接合并', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <style>.plain{color:#333}</style>
      <style media="all">.all{color:#111}</style>
      <style media="screen">.screen{color:#222}</style>
      <style media="(max-width: 600px)">.narrow{width:100%}</style>
      <style media="screen and (max-width: 600px)">.narrow-screen{width:90%}</style>
      <style media="not screen">.not-screen{display:block}</style>
      <link rel="stylesheet" media="(min-width: 1200px)" href="https://example.com/wide.css">
      </head><body><p>正文</p></body></html>`);
    const realSheets = Array.from(doc.styleSheets);
    const wideSheet = fakeSheet({
      href: 'https://example.com/wide.css',
      media: '(min-width: 1200px)',
      rules: [{ cssText: '.wide{width:80%}' }],
    });
    overrideStyleSheets(doc, [...realSheets, wideSheet]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    const top = topLevelCss(css);
    expect(top).toContain('.plain');
    expect(top).toContain('.all');
    expect(top).toContain('.screen');
    expect(top).not.toContain('.narrow');
    expect(top).not.toContain('.narrow-screen');
    expect(top).not.toContain('.not-screen');
    expect(top).not.toContain('.wide');
    expect(css).not.toMatch(/@media\s+(all|screen)\s*\{/);
    expect(css).toMatch(/@media \(max-width: 600px\)\s*\{\s*\.narrow/);
    expect(css).toMatch(/@media screen and \(max-width: 600px\)\s*\{\s*\.narrow-screen/);
    expect(css).toMatch(/@media not screen\s*\{\s*\.not-screen/);
    expect(css).toMatch(/@media \(min-width: 1200px\)\s*\{\s*\.wide/);
  });

  it('回归夹具：print 的 body{width:640px} 不压扁屏幕样式，正常站点规则仍保留', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <style>.article{max-width:720px;margin:0 auto;background:#fff}</style>
      <link rel="stylesheet" media="print" href="https://example.com/print.css">
      </head><body><article class="article"><p>正文内容</p></article></body></html>`);
    const siteSheet = Array.from(doc.styleSheets)[0];
    const printSheet = fakeSheet({
      href: 'https://example.com/print.css',
      media: 'print',
      rules: [{ cssText: 'body{width:640px}' }, { cssText: '.article{margin:0}' }],
    });
    overrideStyleSheets(doc, [siteSheet, printSheet]);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/submissions/45');
    const css = snapshotCss(snapshot.html);
    const top = topLevelCss(css);
    expect(top).toContain('.article');
    expect(top).toMatch(/max-width:\s*720px/);
    expect(top).not.toMatch(/width:\s*640px/);
    expect(css).toMatch(/@media print\s*\{\s*body\s*\{[^}]*width:\s*640px/);
    expect(snapshot.html).toContain('正文内容');
  });

  it('包裹后的 @media 规则仍重写 URL、收集背景图并受 CSS 字节预算约束', () => {
    const doc = loadHtml(`<!doctype html><html><head>
      <base href="https://example.com/post">
      <style media="print">.print-bg{background-image:url('/print-bg.jpg')}</style>
      </head><body><p>正文</p></body></html>`);

    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    const css = snapshotCss(snapshot.html);
    expect(topLevelCss(css)).not.toContain('print-bg');
    expect(css).toMatch(/@media print\s*\{[\s\S]*url\("https:\/\/example\.com\/print-bg\.jpg"\)/);
    expect(snapshot.images).toContain('https://example.com/print-bg.jpg');

    const tiny = buildSnapshotDocument(doc, 'https://example.com/post', { maxCssBytes: 10 });
    expect(snapshotCss(tiny.html)).toBe('');
  });
});
