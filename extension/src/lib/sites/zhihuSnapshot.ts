/**
 * 知乎离线网页快照（问题页 / 回答页 / 专栏）。
 *
 * 只重组正文主栏：问题标题与描述 + 各回答主体（保留原类名，样式由原页 CSSOM
 * 打包提供），问答两栏侧边栏、推荐流、评论与操作条整段剔除；公式（equation
 * 渲染图）作为正文图片保留，离线打开时与普通配图一样落盘显示。
 */

import { t } from '../i18n';
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { ZhihuContent } from './zhihu';
import {
  MAX_ZHIHU_ANSWERS,
  hydrateZhihuImages,
  renderPendingZhihuFormulasAsImages,
} from './zhihu';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  absolutizeSnapshotLinks,
  buildSnapshotShell,
  escapeSnapshotHtml,
  removeSnapshotNodes,
} from './socialSnapshot';

/** 回答体内部的噪音：操作条、评论区、推广与“阅读全文”类跳转。 */
export const ZHIHU_SNAPSHOT_NOISE = [
  '.ContentItem-actions',
  '.RichContent-actions',
  '.AnswerItem-actions',
  '.ContentItem-more',
  '.Comments-container',
  '.Comment',
  '.Recommendations',
  '.Recommendation',
  '.Pc-feedAd',
  '.Commercial',
  '.Ads',
  '.AdblockBanner',
  '.MoreAnswers',
  '.QuestionFollowStatus',
  '.FollowButton',
  '.VoteButton',
  '.Reward',
  '.Post-Sub',
  '.Post-topics',
  'noscript',
];

const ZHIHU_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot .QuestionHeader-title{font-size:24px;line-height:1.4;font-weight:700;margin:0 0 10px}
.fullfold-snapshot .QuestionRichText{font-size:15px;line-height:1.75;color:var(--ff-muted);margin:0 0 8px}
.fullfold-snapshot .Post-Title{font-size:24px;line-height:1.4;font-weight:700;margin:0 0 12px}
.fullfold-snapshot .fullfold-zhihu-meta{margin:0 0 14px;font-size:13px;color:var(--ff-muted)}
.fullfold-snapshot .AnswerItem{padding:18px 0;border-top:1px solid var(--ff-border)}
.fullfold-snapshot .AnswerItem:first-of-type{border-top:0;padding-top:0}
.fullfold-snapshot .AuthorInfo{display:flex;align-items:baseline;gap:10px;margin:0 0 8px}
.fullfold-snapshot .AuthorInfo .UserLink-link{font-weight:600;text-decoration:none}
.fullfold-snapshot .ContentItem-time{font-size:13px;color:var(--ff-muted)}
.fullfold-snapshot .RichText{font-size:16px;line-height:1.8;overflow-wrap:anywhere}
.fullfold-snapshot .RichText img{max-width:100%;height:auto}
.fullfold-snapshot .RichText img.eeimg,
.fullfold-snapshot .RichText .eeimg{display:inline-block;vertical-align:middle;max-width:100%}
.fullfold-snapshot .RichText blockquote{margin:12px 0;padding:4px 14px;border-left:3px solid var(--ff-border);color:var(--ff-muted)}
.fullfold-snapshot .RichText pre{margin:12px 0;padding:12px;overflow:auto;border-radius:8px;background:rgba(127,127,127,.08);font-size:13px}
`;

/** 回答主体的清洗 + 图片绝对化：与正文 markdown 共用同一套规则。 */
function fixBlock(clone: Element, base: string): void {
  removeSnapshotNodes(clone, ZHIHU_SNAPSHOT_NOISE);
  // MathJax 未及时渲染的公式先改回 equation 渲染图，离线快照不露裸 TeX。
  renderPendingZhihuFormulasAsImages(clone);
  hydrateZhihuImages(clone, base);
  absolutizeSnapshotLinks(clone, base);
}

function authorLine(author: string | null, date: string | null): string {
  const parts = [author, date].map((value) => (value ?? '').trim()).filter(Boolean);
  if (parts.length === 0) return '';
  return `<div class="AuthorInfo"><span class="UserLink-link">${escapeSnapshotHtml(
    parts[0],
  )}</span>${parts[1] ? `<span class="ContentItem-time">${escapeSnapshotHtml(parts[1])}</span>` : ''}</div>`;
}

/** 生成知乎离线快照。返回 null 表示没有可用正文。 */
export function buildZhihuSnapshotDocument(
  doc: Document,
  pageUrl: string,
  content: ZhihuContent,
): SnapshotDocument | null {
  const base = doc.baseURI || pageUrl;
  const blocks: string[] = [];
  if (content.kind !== 'column') {
    const titleHtml = content.title
      ? `<h1 class="QuestionHeader-title">${escapeSnapshotHtml(content.title)}</h1>`
      : '';
    let detailHtml = '';
    if (content.detail) {
      const detail = content.detail.cloneNode(true) as Element;
      fixBlock(detail, base);
      detailHtml = detail.outerHTML;
    }
    if (titleHtml || detailHtml) {
      blocks.push(`<div class="QuestionHeader">${titleHtml}${detailHtml}</div>`);
    }
  }
  const answers = content.answers.slice(0, MAX_ZHIHU_ANSWERS);
  for (const answer of answers) {
    const clone = answer.content.cloneNode(true) as Element;
    fixBlock(clone, base);
    blocks.push(`<div class="AnswerItem">${authorLine(answer.author, answer.publishedAt)}${clone.outerHTML}</div>`);
  }
  if (blocks.length === 0) return null;

  const metaParts: string[] = [];
  if (content.columnName) metaParts.push(`专栏：${content.columnName}`);
  if (content.topics.length > 0) metaParts.push(`话题：${content.topics.join('、')}`);
  const metaHtml =
    metaParts.length > 0
      ? `<p class="fullfold-zhihu-meta">${escapeSnapshotHtml(metaParts.join(' · '))}</p>`
      : '';

  const bodyInner =
    content.kind === 'column'
      ? `<article class="Post">${
          content.title ? `<h1 class="Post-Title">${escapeSnapshotHtml(content.title)}</h1>` : ''
        }${metaHtml}${blocks.join('')}</article>`
      : `${metaHtml}${blocks.join('')}`;

  const bodyHtml = buildSnapshotShell({
    site: t('知乎'),
    title: content.title || t('知乎'),
    author: content.author,
    publishedAt: content.publishedAt,
    sourceUrl: pageUrl,
    bodyHtml: bodyInner,
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
    minimal: true,
  });

  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: content.title || t('知乎'),
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${ZHIHU_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
