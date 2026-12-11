// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  cleanFeishuUrl,
  feishuDocxSupported,
  feishuPageKind,
  feishuSiteAdapter,
  parseFeishuDoc,
} from '../src/lib/sites/feishu';

const DOCX_URL = 'https://example.feishu.cn/docx/DoxcnExampleToken001?from=from_copylink';
const IMG_TOKEN = 'BxExampleImageToken01';
const IMG_URL =
  'https://internal-api-drive-stream.feishu.cn/space/api/box/stream/download/v2/cover/' +
  `${IMG_TOKEN}/?fallback_source=1&height=1280&mount_node_token=RcExampleImage01` +
  '&mount_point=docx_image&policy=equal&width=1280';

/**
 * 以下 fixture 的类名/属性按真实公开飞书 docx 页面的编辑器 DOM 构造
 * （.docx-page-block / data-block-type / .ace-line / .code-line-wrapper 等），
 * 文字与图片 token 全部为示例假数据。
 */

const ENTER = '<span data-string="true" data-enter="true" data-leaf="true">\u200b</span>';

const span = (text: string, style = ''): string =>
  `<span data-string="true"${style ? ` style="${style}"` : ''} class="author-example" data-leaf="true">${text}</span>`;

const line = (html: string): string =>
  `<div class="ace-line" data-node="true" dir="auto">${html}${ENTER}</div>`;

const textEditor = (inner: string): string =>
  `<div class="zone-container text-editor hide-placeholder non-empty" data-zone-id="0" data-zone-container="*" data-slate-editor="true" contenteditable="false">${inner}</div>`;

function headingBlock(level: number, text: string, id: number): string {
  return (
    `<div class="block docx-heading${level}-block" data-block-type="heading${level}" data-block-id="${id}" data-record-id="RcHead${id}">` +
    `<div class="heading-block"><div class="heading heading-h${level} heading-block-align-">` +
    `<div class="heading-content">${textEditor(line(span(text)))}</div>` +
    `</div></div></div>`
  );
}

/** 真实页面里标题可携带 .heading-children，后续小节挂在标题块内部。 */
function headingWithChildren(
  level: number,
  text: string,
  id: number,
  children: string,
): string {
  return (
    `<div class="block docx-heading${level}-block" data-block-type="heading${level}" data-block-id="${id}" data-record-id="RcHead${id}">` +
    `<div class="heading-block"><div class="heading heading-h${level} heading-block-align-">` +
    `<div class="heading-content">${textEditor(line(span(text)))}</div>` +
    `</div><div class="heading-children" style="padding-left: 25px;">` +
    `<div class="render-unit-wrapper">${children}</div></div></div></div>`
  );
}

function textBlock(id: number, inner: string): string {
  return (
    `<div class="block docx-text-block" data-block-type="text" data-block-id="${id}" data-record-id="RcText${id}">` +
    `<div class="text-block-wrapper"><div class="text-block">${textEditor(line(inner))}</div></div></div>`
  );
}

function bulletBlock(id: number, text: string, nested = ''): string {
  return (
    `<div class="block docx-bullet-block" data-block-type="bullet" data-block-id="${id}" data-record-id="RcBullet${id}">` +
    `<div class="list-wrapper bullet-list"><div class="list list-style-group-1 list-align-">` +
    `<div contenteditable="false" class="bullet bulletUnedit"><div class="bullet-dot-style">•</div></div>` +
    `<div class="list-content">${textEditor(line(span(text)))}${nested}</div>` +
    `</div></div></div>`
  );
}

function orderedBlock(id: number, order: string, inner: string): string {
  return (
    `<div class="block docx-ordered-block" data-block-type="ordered" data-block-id="${id}" data-record-id="RcOrder${id}">` +
    `<div class="list-wrapper ordered-list"><div class="list list-align-">` +
    `<div contenteditable="false" class="order orderUnedit">${order}</div>` +
    `<div class="list-content">${textEditor(line(inner))}</div>` +
    `</div></div></div>`
  );
}

function codeBlock(id: number, lang: string, codeLines: string[]): string {
  const ace = codeLines
    .map((text, index) => {
      const content = text ? span(text) : '';
      return `<div class="ace-line" data-node="true" dir="auto"><div class="code-line-wrapper" data-line-num="${index + 1}">${content}${ENTER}</div></div>`;
    })
    .join('');
  return (
    `<div class="block docx-code-block" data-block-type="code" data-block-id="${id}" data-record-id="RcCode${id}">` +
    `<div class="docx-code-block-container"><div class="docx-code-block-inner-container"><div class="code-block-resize">` +
    `<div class="resizable-wrapper" contenteditable="false"><div class="editor-kit-code-block code-block code-fold-block" spellcheck="false">` +
    `<div contenteditable="false" class="ignore-dom"><div class="code-block-header uneditable">` +
    `<div class="code-block-caption"><div class="caption-editor-area"><div class="zone-container editor-kit-container caption-editor code-block-caption-editor">${line('')}</div></div></div>` +
    `<div class="code-block-header-toolbar"><span class="code-block-header-btn-con">` +
    `<button class="code-block-header-btn code-block-header-btn-disable" type="button"><span>${lang}</span></button>` +
    `</span><button type="button" class="ud__button code-copy ghost-btn"><svg width="22" height="22"></svg><span>复制</span></button></div>` +
    `</div></div>` +
    `<div class="code-block-content"><div class="code-block-line" contenteditable="false"></div>` +
    `<div class="zone-container text-editor hide-placeholder non-empty code-block-zone-container" data-zone-id="${id}" data-zone-container="*" data-slate-editor="true" contenteditable="false">${ace}</div>` +
    `</div></div></div></div></div></div></div>`
  );
}

function quoteBlock(id: number, text: string): string {
  return (
    `<div class="block docx-quote_container-block" data-block-type="quote_container" data-block-id="${id}" data-record-id="RcQuote${id}">` +
    `<div class="quote-container-block"><div class="quote-container-block-children">` +
    `<div class="render-unit-wrapper quote-container-render-unit">${textBlock(id + 1, span(text))}</div>` +
    `</div></div></div>`
  );
}

function imageBlock(id: number): string {
  const src =
    'https://internal-api-drive-stream.feishu.cn/space/api/box/stream/download/v2/cover/' +
    `${IMG_TOKEN}/?fallback_source=1&amp;height=1280&amp;mount_node_token=RcExampleImage01` +
    '&amp;mount_point=docx_image&amp;policy=equal&amp;width=1280';
  return (
    `<div class="block docx-image-block" data-block-type="image" data-block-id="${id}" data-record-id="RcImage${id}">` +
    `<div class="block-comment image-block-comment"><div contenteditable="false">` +
    `<div class="image-block align-center with-caption" contenteditable="false" image-token="${IMG_TOKEN}">` +
    `<div class="image-block-width-wrapper flash-block-content" style="width: 900px;">` +
    `<div class="image-block-container" style="width: 900px; padding-top: 82%;"><div class="resizable-wrapper" contenteditable="false">` +
    `<div class="img"><img alt="示例配图" draggable="false" crossorigin="use-credentials" src="${src}" class="docx-image j-drag-cls success" width="900" height="738"></div>` +
    `</div></div></div></div></div></div></div>`
  );
}

function dividerBlock(id: number): string {
  return (
    `<div class="block docx-divider-block" data-block-type="divider" data-block-id="${id}" data-record-id="RcDivider${id}">` +
    `<div class="block-content-container" contenteditable="false"><div class="divider-block">` +
    `<div class="divider-block__container j-drag-cls"><div class="divider-block__content"></div></div>` +
    `</div></div></div>`
  );
}

function calloutBlock(id: number, emoji: string, text: string): string {
  return (
    `<div class="block docx-callout-block" data-block-type="callout" data-block-id="${id}" data-record-id="RcCallout${id}">` +
    `<div class="block-comment callout-block-comment"><div class="docx-callout-block-container docx-block-align-left">` +
    `<div class="docx-callout-block-inner-container"><div class="callout-block">` +
    `<div contenteditable="false" class="callout-emoji-container emoji-for-heading1">` +
    `<div class="callout-block-emoji disabled"><span class="emoji-mart-emoji emoji-mart-emoji-native"><span>${emoji}</span></span></div></div>` +
    `<div class="callout-block-children"><div class="render-unit-wrapper callout-render-unit">` +
    `${textBlock(id + 1, span(text))}` +
    `</div></div></div></div></div></div></div>`
  );
}

function docxFixture(): string {
  return `
    <div class="block docx-page-block" data-block-type="page" data-block-id="1" data-record-id="RcPageExample">
      <div><div>
        <div class="layer-popup suspension-comment-area"><button class="comment-btn"><span>加评论</span></button></div>
        <div class="page-block root-block" data-slate-editor="true" data-content-editable-root="true">
          <div class="zone-container editor-kit-container outer-controlled-zone notranslate">
            <div class="page-block-header page-block-header__custom_icon">
              <div class="page-block-header-top"><div class="doc-meta-entry-container">文档信息</div></div>
              <h1 class="page-block-content page-block-align-left flash-block-content">${textEditor(line(span('Alice 的示例文档')))}</h1>
              <div><div class="doc-info-swipe-container">最新修改时间为11月16日</div></div>
            </div>
            <div class="page-block-children">
              <div class="root-render-unit-container">
                <div class="render-unit-wrapper">
                  ${headingBlock(2, '安装步骤', 2)}
                  ${textBlock(
                    3,
                    `${span('先安装依赖，然后')}${span('运行示例', 'font-weight:bold;')}${span('，参考')}` +
                      '<span class="outer-u-container docx-outer-link-container" data-inline-wrapper="true">' +
                      '<span class=" author-example link-wrapper link-text-color link-start link-end" data-leaf="true">' +
                      '<a class="link contextmenu-without-copyperm" href="https://example.com/guide" data-link-node="true">' +
                      `<span data-string="true">说明文档</span></a></span></span>`,
                  )}
                  ${bulletBlock(4, '列表第一项', bulletBlock(5, '嵌套子项'))}
                  ${orderedBlock(
                    6,
                    '1.',
                    `执行 <span class="inline-code inline-code_start inline-code_end" spellcheck="false"><span data-string="true">npm install</span></span> 安装依赖`,
                  )}
                  ${codeBlock(7, 'Bash', ['npm install fullfold-example', '', '  echo "done"'])}
                  ${quoteBlock(8, '这是一段引用内容')}
                  ${imageBlock(10)}
                  ${dividerBlock(11)}
                  ${calloutBlock(12, '💡', '提示：先阅读文档。')}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div></div>
    </div>`;
}

describe('飞书文档适配', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '<title>Alice 的示例文档 - 飞书云文档</title>';
  });

  it('只接管云文档路径：docx 命中，首页/登录/仿冒域不误触发', () => {
    expect(feishuPageKind('https://feishu.cn/docx/DoxcnExampleToken001')).toBe('docx');
    expect(feishuPageKind('https://my.feishu.cn/docx/DoxcnExampleToken001')).toBe('docx');
    expect(feishuPageKind('https://team-a.feishu.cn/docx/DoxcnExampleToken001')).toBe('docx');
    expect(findAdapter('https://feishu.cn/docx/DoxcnExampleToken001')?.id).toBe('feishu');
    expect(findAdapter('https://my.feishu.cn/docx/DoxcnExampleToken001')?.id).toBe('feishu');
    expect(findAdapter('https://team-a.feishu.cn/docx/DoxcnExampleToken001')?.id).toBe('feishu');
    expect(cleanFeishuUrl(DOCX_URL)).toBe('https://example.feishu.cn/docx/DoxcnExampleToken001');

    expect(findAdapter('https://www.feishu.cn/')).toBeNull();
    expect(findAdapter('https://www.feishu.cn/search?q=docx')).toBeNull();
    expect(
      findAdapter(
        'https://accounts.feishu.cn/accounts/page/login?redirect_uri=https%3A%2F%2Fexample.feishu.cn',
      ),
    ).toBeNull();
    expect(
      findAdapter('https://open.feishu.cn/document/server-docs/docs/docx-v1/document/create'),
    ).toBeNull();
    expect(findAdapter('https://example.feishu.cn/docx/')).toBeNull();
    expect(findAdapter('https://evil-feishu.cn/docx/DoxcnExampleToken001')).toBeNull();
    expect(findAdapter('https://example.feishu.cn.evil.com/docx/DoxcnExampleToken001')).toBeNull();
    // 其它站点路由不受影响
    expect(findAdapter('https://www.zhihu.com/question/123/answer/456')?.id).toBe('zhihu');
    expect(findAdapter('https://example.com/post')).toBeNull();
  });

  it('非 docx 类型给出不支持提示且不产出正文', async () => {
    document.body.innerHTML = '<div class="bitable-sidebar">多维表格视图</div>';
    const baseUrl = 'https://example.feishu.cn/base/BascnExampleToken01';
    expect(findAdapter(baseUrl)?.id).toBe('feishu');
    expect(feishuDocxSupported('base', document)).toBe(false);
    const probe = feishuSiteAdapter.probe(document, baseUrl);
    expect(probe?.badgeText).toContain('多维表格');
    expect(probe?.description).toContain('暂不支持');
    const extracted = await feishuSiteAdapter.extractArticle(document, window, baseUrl, {});
    expect(extracted.ok).toBe(false);
    if (!extracted.ok) expect(extracted.error).toContain('暂不支持');
    const sheetsUrl = 'https://example.feishu.cn/sheets/ShtcnExampleToken01';
    const collected = await feishuSiteAdapter.collectImages?.(document, window, sheetsUrl, {});
    expect(collected ?? null).toBeNull();
  });

  it('docx 正文按真实块结构保序转换', async () => {
    document.body.innerHTML = docxFixture();
    const result = await feishuSiteAdapter.extractArticle(document, window, DOCX_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const markdown = result.article.markdown;
    expect(markdown.startsWith('# Alice 的示例文档')).toBe(true);
    expect(markdown).toContain('先安装依赖，然后**运行示例**，参考[说明文档](https://example.com/guide)');
    expect(markdown).toContain('- 列表第一项');
    expect(markdown).toContain('  - 嵌套子项');
    expect(markdown).toContain('1. 执行 `npm install` 安装依赖');
    expect(markdown).toContain('> 这是一段引用内容');
    expect(markdown).toContain('> 💡 提示：先阅读文档。');
    expect(markdown).toContain('---');

    const ordered = [
      '## 安装步骤',
      '先安装依赖',
      '- 列表第一项',
      '  - 嵌套子项',
      '1. 执行 `npm install` 安装依赖',
      '```bash',
      '> 这是一段引用内容',
      '![示例配图](',
      '---',
      '> 💡 提示：先阅读文档。',
    ].map((needle) => {
      const index = markdown.indexOf(needle);
      expect(index, `缺少片段：${needle}`).toBeGreaterThanOrEqual(0);
      return index;
    });
    for (let i = 1; i < ordered.length; i += 1) {
      expect(ordered[i]!, '块顺序必须与页面一致').toBeGreaterThan(ordered[i - 1]!);
    }
    expect(result.article.title).toBe('Alice 的示例文档');
    expect(result.article.site).toBe('feishu.cn');
    expect(result.article.sourceUrl).toBe('https://example.feishu.cn/docx/DoxcnExampleToken001');
  });

  it('代码块保留语言标签、空行与缩进', () => {
    document.body.innerHTML = docxFixture();
    const model = parseFeishuDoc(document, DOCX_URL);
    expect(model).not.toBeNull();
    // 旧行为（无飞书适配）整篇都拿不到；新行为代码块必须有语言围栏且内容逐字保留
    expect(model!.markdown).toContain(
      '```bash\nnpm install fullfold-example\n\n  echo "done"\n```',
    );
    // 代码块头部按钮文案（复制）不得混进正文
    expect(model!.markdown).not.toContain('复制');
  });

  it('图片清单与快照一致，快照剔除编辑器 UI 且正文可离线显示', async () => {
    document.body.innerHTML = docxFixture();
    const result = await feishuSiteAdapter.extractArticle(document, window, DOCX_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.inlineImages).toEqual([IMG_URL]);
    expect(article.cover).toBe(IMG_URL);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-snapshot-shell');
    expect(snapshot).toContain('docx-page-block');
    expect(snapshot).toContain(IMG_URL.replace(/&/g, '&amp;'));
    expect(snapshot).toContain('Alice 的示例文档');
    expect(snapshot).toContain('这是' + '一段引用内容');
    expect(snapshot).toContain('npm install fullfold-example');
    expect(snapshot).toContain('提示：先阅读文档。');
    // 编辑器 UI 不进入离线快照
    expect(snapshot).not.toContain('加评论');
    expect(snapshot).not.toContain('layer-popup');
    expect(snapshot).not.toContain('doc-meta-entry-container');
    expect(snapshot).not.toContain('data-slate-editor');
    expect(snapshot).not.toContain('code-copy');
    // 快照图片与下载清单必须是同一个地址（解析后只差 HTML 实体转义）
    expect(article.inlineImages.filter((url) => url === IMG_URL)).toHaveLength(1);
  });

  it('collectImages 与 probe 计数一致（宽高取自编辑器展示尺寸）', async () => {
    document.body.innerHTML = docxFixture();
    const probe = feishuSiteAdapter.probe(document, DOCX_URL);
    expect(probe?.badgeText).toBe('已识别：飞书文档');
    expect(probe?.imageCountHint).toBe(1);
    expect(probe?.preferredTab).toBe('article');
    const collected = await feishuSiteAdapter.collectImages?.(document, window, DOCX_URL, {});
    expect(collected?.images).toHaveLength(1);
    expect(collected?.images[0]).toMatchObject({
      url: IMG_URL,
      alt: '示例配图',
      width: 900,
      height: 738,
    });
    expect(collected?.pageTitle).toBe('Alice 的示例文档');
  });

  it('知识库页面按实际渲染决定：渲染出 docx 才接管', async () => {
    const wikiUrl = 'https://example.feishu.cn/wiki/WikcnExampleToken01';
    document.body.innerHTML = '<div class="bitable-block">多维表格视图</div>';
    expect(feishuDocxSupported('wiki', document)).toBe(false);
    expect(feishuSiteAdapter.probe(document, wikiUrl)?.description).toContain('暂不支持');
    document.body.innerHTML = docxFixture();
    expect(feishuDocxSupported('wiki', document)).toBe(true);
    const probe = feishuSiteAdapter.probe(document, wikiUrl);
    expect(probe?.badgeText).toBe('已识别：飞书文档');
    expect(probe?.imageCountHint).toBe(1);
    const result = await feishuSiteAdapter.extractArticle(document, window, wikiUrl, {});
    expect(result.ok).toBe(true);
  });

  it('标题携带 heading-children 时嵌套块保序且图片计入清单', async () => {
    // 结构来自公开文档真实 DOM：「应用管理」h3 下挂 heading4+段落（heading-children）。
    document.body.innerHTML = `
      <div class="block docx-page-block" data-block-type="page" data-block-id="1" data-record-id="RcPageExample">
        <div class="page-block-header"><h1 class="page-block-content">${textEditor(line(span('嵌套块示例')))}</h1></div>
        <div class="page-block-children"><div class="root-render-unit-container"><div class="render-unit-wrapper">
          ${headingWithChildren(
            3,
            '应用管理',
            20,
            headingWithChildren(4, '登录策略', 21, textBlock(22, span('登录策略段落内容'))) +
              textBlock(23, span('应用级权限说明')) +
              imageBlock(24),
          )}
        </div></div></div>
      </div>`;
    const result = await feishuSiteAdapter.extractArticle(document, window, DOCX_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const markdown = result.article.markdown;
    const order = ['### 应用管理', '#### 登录策略', '登录策略段落内容', '应用级权限说明', '![示例配图]('].map(
      (needle) => {
        const index = markdown.indexOf(needle);
        expect(index, `缺少片段：${needle}`).toBeGreaterThanOrEqual(0);
        return index;
      },
    );
    for (let i = 1; i < order.length; i += 1) {
      expect(order[i]!, '嵌套块顺序必须与页面一致').toBeGreaterThan(order[i - 1]!);
    }
    // 旧实现只输出标题文本，整段嵌套正文与图片全部丢失
    expect(result.article.inlineImages).toEqual([IMG_URL]);
    expect(result.article.snapshotHtml ?? '').toContain(IMG_URL.replace(/&/g, '&amp;'));
    expect(feishuSiteAdapter.probe(document, DOCX_URL)?.imageCountHint).toBe(1);
  });

  it('图片 src 是占位、data-src 是真实地址时 Markdown 与快照取同一地址', async () => {
    const lazySrc = IMG_URL.replace(/&/g, '&amp;');
    document.body.innerHTML = `
      <div class="block docx-page-block" data-block-type="page" data-block-id="1" data-record-id="RcPageExample">
        <div class="page-block-header"><h1 class="page-block-content">${textEditor(line(span('懒加载图片示例')))}</h1></div>
        <div class="page-block-children"><div class="root-render-unit-container"><div class="render-unit-wrapper">
          <div class="block docx-image-block" data-block-type="image" data-block-id="9" data-record-id="RcImage9">
            <div class="image-block" contenteditable="false" image-token="${IMG_TOKEN}">
              <div class="img"><img alt="懒加载配图" src="data:image/png;base64,AAAA" data-src="${lazySrc}" class="docx-image" width="640" height="480"></div>
            </div>
          </div>
        </div></div></div>
      </div>`;
    const result = await feishuSiteAdapter.extractArticle(document, window, DOCX_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.inlineImages).toEqual([IMG_URL]);
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).toContain(IMG_URL.replace(/&/g, '&amp;'));
    // 占位图不能留在快照里
    expect(snapshot).not.toContain('src="data:image/png');
  });

  it('正文尚未渲染时给出等待提示而不是空文章', async () => {
    document.body.innerHTML =
      '<div class="docx-page-block" data-block-type="page"><div class="page-block-header">' +
      '<h1 class="page-block-content"><div class="zone-container text-editor"></div></h1></div>' +
      '<div class="page-block-children"></div></div>';
    const probe = feishuSiteAdapter.probe(document, DOCX_URL);
    expect(probe?.description).toContain('还没读取到');
    const result = await feishuSiteAdapter.extractArticle(document, window, DOCX_URL, {});
    expect(result.ok).toBe(false);
  });
});
