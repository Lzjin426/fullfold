/**
 * Pinterest 离线网页快照：pin 页给大图 + 描述 + 作者；图板页按网格顺序竖排全部
 * pin 原图。页面外壳与登录浮层全部剔除，只保留可离线浏览的图面。
 */

import { t } from '../i18n';
import type { SnapshotDocument } from '../snapshot';
import { buildSnapshotDocument } from '../snapshot';
import type { PinterestContent } from './pinterest';
import {
  SOCIAL_SNAPSHOT_FALLBACK_CSS,
  buildSnapshotShell,
  escapeSnapshotHtml,
} from './socialSnapshot';

const PINTEREST_SNAPSHOT_EXTRA_CSS = `
.fullfold-snapshot .fullfold-pinterest-gallery{display:flex;flex-direction:column;gap:14px;margin:14px 0}
.fullfold-snapshot .fullfold-pinterest-gallery img{display:block;width:100%;border-radius:14px}
.fullfold-snapshot .fullfold-pinterest-desc{font-size:16px;line-height:1.7;margin:0 0 8px;white-space:pre-wrap}
.fullfold-snapshot .fullfold-pinterest-meta{font-size:13px;color:var(--ff-muted);margin:0 0 10px}
`;

function galleryHtml(images: string[], altBase: string): string {
  const figures = images
    .map(
      (url, index) =>
        `<img src="${escapeSnapshotHtml(url)}" alt="${escapeSnapshotHtml(
          `${altBase} ${index + 1} / ${images.length}`,
        )}" loading="eager">`,
    )
    .join('');
  return `<div class="fullfold-pinterest-gallery" data-fullfold-gallery="1">${figures}</div>`;
}

export function buildPinterestSnapshotDocument(
  doc: Document,
  pageUrl: string,
  content: PinterestContent,
): SnapshotDocument | null {
  if (content.images.length === 0) return null;
  const metaParts = [content.author, content.kind === 'board' ? t('图板') : 'Pinterest']
    .map((value) => (value ?? '').trim())
    .filter(Boolean);
  const meta = metaParts.length
    ? `<p class="fullfold-pinterest-meta">${escapeSnapshotHtml(metaParts.join(' · '))}</p>`
    : '';
  const description = content.description
    ? `<p class="fullfold-pinterest-desc">${escapeSnapshotHtml(content.description)}</p>`
    : '';
  const bodyInner = `${meta}${description}${galleryHtml(content.images, content.title)}`;

  const bodyHtml = buildSnapshotShell({
    site: 'Pinterest',
    title: content.title,
    author: content.author,
    publishedAt: null,
    sourceUrl: pageUrl,
    bodyHtml: bodyInner,
    footNote: t('由 Fullfold 保存的离线网页快照 · 内容版权归原作者所有'),
  });

  return buildSnapshotDocument(doc, pageUrl, {
    bodyHtml,
    documentTitle: content.title,
    fallbackCss: `${SOCIAL_SNAPSHOT_FALLBACK_CSS}\n${PINTEREST_SNAPSHOT_EXTRA_CSS}`,
    includeCssBackgrounds: false,
    includeLiveBackgrounds: false,
  });
}
