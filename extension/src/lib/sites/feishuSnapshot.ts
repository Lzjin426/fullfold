/**
 * 飞书文档离线快照：克隆 docx 主栏并保留原类名（样式由原页 CSSOM 打包提供）。
 *
 * - 剔除评论浮层、折叠手柄、零宽占位节点与代码复制按钮，语言标签保留；
 * - 图片改写为签名地址的绝对 URL（离线由下载清单落盘），data:/blob: 占位图删除；
 * - 组合式 body 走 buildSnapshotDocument 的 composed 分支：html/body 主题样式清空，
 *   站点原样式优先、兜底样式托底；外链样式表全部失败时正文仍可读。
 */
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { FeishuDocModel } from './feishu';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotLinks,
  buildSnapshotShell,
  removeSnapshotNodes,
} from './socialSnapshot';

/** 编辑器 UI 噪音：评论按钮/浮层、元信息入口、折叠手柄、零宽占位、复制按钮。 */
export const FEISHU_SNAPSHOT_NOISE = [
  '.layer-popup',
  '.suspension-comment-area',
  '.comment-btn',
  '.doc-meta-entry-container',
  '.doc-info-swipe-container',
  '.doc-ai-summary-mount-point',
  '.docx-block-zero-space',
  '.fold-wrapper',
  '.code-copy',
  '.docx-block-add-button',
  '.block-mask',
  'noscript',
];

const FEISHU_SNAPSHOT_EXTRA_CSS = `
.fullfold-feishu-editor{max-width:960px;margin:0 auto}
.fullfold-snapshot .docx-page-block{max-width:100%;margin:0 auto;padding:4px 0}
.fullfold-snapshot .page-block-header{margin:0 0 18px}
.fullfold-snapshot .page-block-content{font-size:28px;line-height:1.4;font-weight:700;margin:0 0 8px}
.fullfold-snapshot .heading-block{margin:18px 0 6px}
.fullfold-snapshot .heading-h1{font-size:24px;line-height:1.4;font-weight:700}
.fullfold-snapshot .heading-h2{font-size:20px;line-height:1.45;font-weight:650}
.fullfold-snapshot .heading-h3{font-size:18px;line-height:1.5;font-weight:600}
.fullfold-snapshot .ace-line{white-space:pre-wrap;overflow-wrap:anywhere}
.fullfold-snapshot .text-block{margin:6px 0;line-height:1.75}
.fullfold-snapshot .list{margin:4px 0;line-height:1.7}
.fullfold-snapshot .list-content{min-width:0}
.fullfold-snapshot .docx-code-block{margin:12px 0}
.fullfold-snapshot .code-block-content{overflow:auto;border-radius:8px;background:rgba(127,127,127,.08);padding:8px 12px}
.fullfold-snapshot .code-block-content .ace-line{font-family:ui-monospace,SFMono-Regular,Consolas,"Courier New",monospace;font-size:13px;line-height:1.6}
.fullfold-snapshot .code-block-header{display:flex;align-items:center;justify-content:space-between;font-size:12px;color:var(--ff-muted);margin:0 0 4px}
.fullfold-snapshot .quote-container-block{margin:10px 0;padding:2px 14px;border-left:3px solid var(--ff-border);color:var(--ff-muted)}
.fullfold-snapshot .docx-callout-block{margin:12px 0;padding:10px 14px;border:1px solid var(--ff-border);border-radius:8px}
.fullfold-snapshot .callout-emoji-container{display:inline-block;margin-right:6px}
.fullfold-snapshot .docx-image-block{margin:12px 0}
.fullfold-snapshot .image-block img{max-width:100%;height:auto;border-radius:6px}
.fullfold-snapshot .divider-block__content{border-top:1px solid var(--ff-border);height:0}
.fullfold-snapshot .bullet,.fullfold-snapshot .order{margin-right:6px;flex:none}
.fullfold-snapshot .code-block-header-btn{all:unset;font-size:12px}
`;

function absoluteSnapshotUrl(raw: string, base: string): string | null {
  const value = raw.trim();
  if (!value || /^(data:|blob:|about:)/i.test(value)) return null;
  try {
    const url = new URL(value, base);
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

/** 生成飞书文档离线快照。返回 null 表示页面上没有 docx 主栏。 */
export function buildFeishuSnapshotDocument(
  doc: Document,
  pageUrl: string,
  model: FeishuDocModel,
): SnapshotDocument | null {
  const root = doc.querySelector('.docx-page-block');
  if (!root) return null;
  const base = doc.baseURI || pageUrl;
  const clone = root.cloneNode(true) as Element;
  removeSnapshotNodes(clone, FEISHU_SNAPSHOT_NOISE);

  for (const img of Array.from(clone.querySelectorAll('img'))) {
    const resolved = absoluteSnapshotUrl(img.getAttribute('src') ?? '', base);
    for (const attr of ['srcset', 'sizes', 'loading', 'crossorigin', 'data-src', 'draggable']) {
      img.removeAttribute(attr);
    }
    if (!resolved) {
      img.remove();
      continue;
    }
    img.setAttribute('src', resolved);
    if (!img.getAttribute('alt')) img.setAttribute('alt', '');
  }

  // 编辑器属性离线没有意义；残留会误导浏览器进入编辑态。
  for (const el of Array.from(
    clone.querySelectorAll('[contenteditable],[spellcheck],[tabindex],[data-slate-editor]'),
  )) {
    el.removeAttribute('contenteditable');
    el.removeAttribute('spellcheck');
    el.removeAttribute('tabindex');
    el.removeAttribute('data-slate-editor');
  }
  absolutizeSnapshotLinks(clone, base);

  const bodyHtml = buildSnapshotShell({
    site: '飞书',
    title: model.title,
    sourceUrl: pageUrl,
    bodyHtml: `<div class="docx-editor fullfold-feishu-editor">${clone.outerHTML}</div>`,
    footNote: '由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有',
    minimal: true,
  });

  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: model.title,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${FEISHU_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
