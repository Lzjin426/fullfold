// @vitest-environment jsdom
/**
 * 科研 / 数据 / 政府门户离线质量检查（去隐私化最小样本 + 真实适配器，不联网）：
 * data.nlr.gov/submissions/45、arXiv、Nature、维基百科。
 */
import { describe, expect, it } from 'vitest';
import {
  expectAbsent,
  expectArticle,
  expectImagesListed,
  expectOrder,
  fakeXWindow,
  loadPage,
  markdownImageTargets,
} from './helpers';
import {
  ARXIV_ABS_COMMENTS,
  ARXIV_ABS_SUBJECT,
  ARXIV_ABS_TEXT,
  ARXIV_ABS_TITLE,
  ARXIV_AUTHORS,
  ARXIV_DUP_FULL_AUTHOR_LIST,
  ARXIV_DUP_FULL_AUTHORS,
  ARXIV_DUP_META_AUTHORS,
  ARXIV_DATE,
  ARXIV_DOI,
  ARXIV_FIGURE,
  ARXIV_TITLE,
  NATURE_AUTHORS,
  NATURE_DOI,
  NATURE_FIGURE,
  NATURE_PUBLISHED,
  NATURE_TITLE,
  NLR_AUTHOR,
  NLR_CATALOG_AUTHORS,
  NLR_CATALOG_KEYWORDS,
  NLR_CATALOG_PUBLISHED,
  NLR_CATALOG_RESOURCE_ROWS,
  NLR_CATALOG_TITLE,
  NLR_DOI,
  NLR_IMAGE_1,
  NLR_IMAGE_2,
  NLR_PUBLISHED,
  NLR_TABLE_ROWS,
  NLR_TITLE,
  RESEARCH_URLS,
  WIKI_DOI,
  WIKI_IMAGE,
  WIKI_PUBLISHED,
  WIKI_TITLE,
  buildArxivAbsPage,
  buildArxivDuplicateAuthorsPage,
  buildArxivPage,
  buildNaturePage,
  buildNlrCatalogPage,
  buildNlrSubmissionPage,
  buildWikipediaPage,
} from './public-research-fixtures';
import { extractArticleFromLiveDocumentAsync } from '../../src/lib/article';

async function extractResearch(html: string, url: string) {
  const doc = loadPage(html);
  return extractArticleFromLiveDocumentAsync(doc, fakeXWindow(url), { expandThread: false });
}

function snapshotOf(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function snapshotCss(html: string): string {
  return snapshotOf(html).querySelector('style[data-fullfold-snapshot]')?.textContent ?? '';
}

/** 去掉所有 @media 块，只看屏幕顶层规则。 */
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

describe('科研/政府门户：data.nlr.gov/submissions/45', () => {
  it('正文/表格/关键词/DOI 齐全，打印样式不裸合并到屏幕，推荐与评论隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildNlrSubmissionPage(), RESEARCH_URLS.nlr),
    );
    expect(article.title).toBe(NLR_TITLE);
    expect(article.author).toBe(NLR_AUTHOR);
    expect(article.published_at).toBe(NLR_PUBLISHED);
    expect(article.markdown).toContain('摘要：本数据提交汇总 2026 年示例城市空气质量年度统计结果。');
    expect(article.markdown).toContain('关键词：空气质量、PM2.5、开放数据');
    expect(article.markdown).toContain(NLR_DOI);
    for (const row of NLR_TABLE_ROWS) {
      for (const cell of row) expect(article.markdown).toContain(cell);
    }
    expectOrder(article.markdown, [
      '字段说明',
      '示例市甲',
      '示例市乙',
      '示例市丙',
      '示例市丁',
      '示例市戊',
      '引用与许可',
      NLR_DOI,
    ]);
    expectAbsent(article.markdown, [
      '国家数据开放平台',
      '分享 · 打印',
      '数据集信息',
      '下载次数',
      '其他示例数据集',
      '示例评论不应进入正文',
      '屏幕态颜色标记',
      '国家数据开放平台示例页脚',
    ]);
    expect(article.inlineImages).toEqual([NLR_IMAGE_1, NLR_IMAGE_2]);
    expect(article.cover).toBe(NLR_IMAGE_1);
    expect(markdownImageTargets(article.markdown)).toEqual([NLR_IMAGE_1, NLR_IMAGE_2]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(NLR_TITLE);
    expect(snapshot).toContain(NLR_DOI);
    expect(snapshot).toContain('submission-sidebar');
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.submission-toolbar')).toBeNull();
    expect(snapshotBody.querySelector('.submission-related')).toBeNull();
    expect(snapshotBody.querySelector('.submission-comments')).toBeNull();
    expectAbsent(snapshotBody.textContent ?? '', ['示例评论不应进入正文', '其他示例数据集']);
    expectImagesListed(snapshot, article.inlineImages);

    const css = snapshotCss(snapshot);
    const top = topLevelCss(css);
    expect(top).toContain('.submission-main');
    expect(top).not.toMatch(/width:\s*680px/);
    expect(top).not.toMatch(/max-width:\s*480px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*width:\s*680px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*max-width:\s*480px/);
    expect(snapshot.match(/width:\s*680px/g)?.length ?? 0).toBe(1);
  });
});

describe('科研/政府门户（真实结构）：data.nlr.gov Drupal 11 NLR Data Catalog', () => {
  it('真实字段正文/表格/关键词/引用/作者日期与图片齐全，隐藏弹窗、导航、联系方式与页脚隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildNlrCatalogPage(), RESEARCH_URLS.nlr),
    );
    expect(article.title).toBe(NLR_CATALOG_TITLE);
    expect(article.author).toBe(NLR_CATALOG_AUTHORS);
    expect(article.published_at).toBe(NLR_CATALOG_PUBLISHED);
    expect(article.markdown).toContain('示例摘要：本数据集汇总 2026 年示例城市空气质量年度统计结果。');
    expect(article.markdown).toContain('图 1：示例城市空气质量年度统计。');
    for (const row of NLR_CATALOG_RESOURCE_ROWS) {
      for (const cell of row) expect(article.markdown).toContain(cell);
    }
    expect(article.markdown).toContain(`Keywords: ${NLR_CATALOG_KEYWORDS.join(', ')}`);
    expect(article.markdown).toContain('Author Information');
    expect(article.markdown).toContain('Alice Chen, Example Research Institute');
    expect(article.markdown).toContain('Cite This Dataset');
    expect(article.markdown).toContain('Chen, Alice, and Bob Jones.');
    expect(article.markdown).toContain(NLR_DOI);
    expect(article.markdown).toContain('CC BY 4.0');
    expectOrder(article.markdown, [
      '示例摘要',
      '示例报告.pdf',
      '示例采样.zip',
      '示例地图.zip',
      'Keywords',
      'GRC',
      'Cite This Dataset',
      NLR_DOI,
    ]);
    expectAbsent(article.markdown, [
      'Main navigation',
      'User account menu',
      'Log in',
      'Browse',
      '版本历史弹窗不应进入正文',
      'Data resource version history',
      'alice@example.org',
      '303.555.0100',
      'NLR Data Catalog footer 示例页脚',
    ]);
    expect(article.markdown).not.toMatch(/\|\s*History\s*\|/i);
    expect(article.inlineImages).toEqual([NLR_IMAGE_1]);
    expect(article.cover).toBe(NLR_IMAGE_1);
    expect(markdownImageTargets(article.markdown)).toEqual([NLR_IMAGE_1]);

    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(NLR_CATALOG_TITLE);
    expect(snapshot).toContain(NLR_DOI);
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.modal')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
    expectAbsent(snapshotBody.textContent ?? '', ['版本历史弹窗不应进入正文']);

    const css = snapshotCss(snapshot);
    const top = topLevelCss(css);
    expect(top).toContain('.dataset-content');
    expect(top).not.toMatch(/width:\s*640px/);
    expect(top).not.toMatch(/max-width:\s*420px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*width:\s*640px/);
    expect(css).toMatch(/@media print\s*\{[\s\S]*max-width:\s*420px/);
  });
});

describe('科研门户：作者规范化去重（arXiv 真实可见全名 + meta Last, First）', () => {
  it('content.md 头部作者仅保留全名一次，item.author 与顺序不变', async () => {
    const article = expectArticle(
      await extractResearch(buildArxivDuplicateAuthorsPage(), RESEARCH_URLS.arxivAbs),
    );
    expect(article.title).toBe(ARXIV_ABS_TITLE);
    expect(article.author).toBe(ARXIV_DUP_FULL_AUTHOR_LIST);
    expect(article.markdown).toContain(`*作者：${ARXIV_DUP_FULL_AUTHOR_LIST} · 发布：2026-12-01*`);
    expect(article.markdown.match(/作者：/g)?.length).toBe(1);
    for (const name of ARXIV_DUP_FULL_AUTHORS) {
      expect(article.markdown.split(name).length - 1).toBe(1);
    }
    for (const reversed of ARXIV_DUP_META_AUTHORS) {
      expect(article.markdown).not.toContain(reversed);
    }
    expect(article.published_at).toBe('2026-12-01');
  });
});

describe('科研门户：arXiv /html/ 全文页（ar5iv 结构）', () => {
  it('标题/多作者/日期/摘要/图表/代码缩进与 DOI 引用保留，导航与转换提示隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildArxivPage(), RESEARCH_URLS.arxivHtml),
    );
    expect(article.title).toBe(ARXIV_TITLE);
    expect(article.author).toBe(ARXIV_AUTHORS);
    expect(article.published_at).toBe(ARXIV_DATE);
    expect(article.markdown).toContain('合成摘要');
    expect(article.markdown).toContain('1 引言');
    expect(article.markdown).toContain('图 1：示例架构流程');
    expect(article.markdown).toContain('表 1：示例参数表');
    expect(article.markdown).toContain('batch');
    expect(article.markdown).toContain('0.01');
    expect(article.markdown).toContain('for i in range(3):\n    print(i)');
    expect(article.markdown).toContain(ARXIV_DOI);
    expect(article.markdown).toContain('10.1000/example.ref');
    expectOrder(article.markdown, [
      'Submitted on 1 Dec 2026',
      ARXIV_DOI,
      '合成摘要',
      '1 引言',
      ARXIV_FIGURE,
      'batch',
      'References',
      '10.1000/example.ref',
    ]);
    expectAbsent(article.markdown, [
      'Back to arXiv',
      'HTML conversions sometimes display errors',
      'About arXiv',
      '示例页脚',
    ]);
    expect(article.inlineImages).toEqual([ARXIV_FIGURE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(ARXIV_TITLE);
    expect(snapshot).toContain('10.1000/example.ref');
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.arxiv-header')).toBeNull();
    expect(snapshotBody.querySelector('.arxiv-banner')).toBeNull();
    expect(snapshotBody.querySelector('.arxiv-footer')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});

describe('科研门户：arXiv /abs/ 真实摘要页（阻断 1 回归）', () => {
  it('Title/Authors/Abstract 描述符剥离，多作者/日期/Subjects/DOI 与正文完整，下载服务与提交历史隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildArxivAbsPage(), RESEARCH_URLS.arxivAbs),
    );
    expect(article.title).toBe(ARXIV_ABS_TITLE);
    expect(article.author).toBe(ARXIV_AUTHORS);
    expect(article.published_at).toBe(ARXIV_DATE);
    expect(article.markdown).toContain(ARXIV_ABS_TEXT);
    expect(article.markdown).toContain(ARXIV_ABS_COMMENTS);
    expect(article.markdown).toContain(ARXIV_ABS_SUBJECT);
    expect(article.markdown).toContain(ARXIV_DOI);
    expect(article.markdown).toContain('Subjects:');
    expect(article.markdown).toContain('Cite as:');
    expectAbsent(article.markdown, [
      'Title:',
      'Authors:',
      'Abstract:',
      'Download PDF',
      'Other Formats',
      'Submission history',
      'From: Alice',
      'Back to arXiv',
      'About arXiv',
      '示例页脚',
    ]);
    expect(article.inlineImages).toEqual([]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(ARXIV_ABS_TITLE);
    expect(snapshot).toContain(ARXIV_DOI);
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.extra-services')).toBeNull();
    expect(snapshotBody.querySelector('.submission-history')).toBeNull();
    expect(snapshotBody.querySelector('.arxiv-header')).toBeNull();
    expect(snapshotBody.querySelector('.arxiv-footer')).toBeNull();
  });

  it('abs 页缺 .authors 链接时从多条 meta citation_author 的 content 回退出全部作者', async () => {
    const article = expectArticle(
      await extractResearch(
        buildArxivAbsPage({ omitAuthorLinks: true }),
        RESEARCH_URLS.arxivAbs,
      ),
    );
    expect(article.author).toBe(ARXIV_AUTHORS);
    expect(article.title).toBe(ARXIV_ABS_TITLE);
    expect(article.published_at).toBe(ARXIV_DATE);
    expect(article.markdown).toContain(ARXIV_ABS_TEXT);
  });
});

describe('期刊：Nature 论文页', () => {
  it('多作者/日期/摘要/图表/代码缩进与参考文献 DOI 保留，分享与推荐隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildNaturePage(), RESEARCH_URLS.nature),
    );
    expect(article.title).toBe(NATURE_TITLE);
    expect(article.author).toBe(NATURE_AUTHORS);
    expect(article.published_at).toBe(NATURE_PUBLISHED);
    expect(article.markdown).toContain('合成摘要');
    expect(article.markdown).toContain('示例图注');
    expect(article.markdown).toContain('离线样本');
    expect(article.markdown).toContain('def snapshot_layout(width):\n    return width * 0.5');
    expect(article.markdown).toContain(NATURE_DOI);
    expect(article.markdown).toContain('10.1000/example.nature.ref');
    expect(article.markdown).toContain('要点一：保留标题与作者');
    expectAbsent(article.markdown, [
      'Share this article',
      'Recommended articles',
      'Related subjects',
      'Nature footer',
    ]);
    expect(article.inlineImages).toEqual([NATURE_FIGURE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(NATURE_TITLE);
    expect(snapshot).toContain(NATURE_DOI);
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.c-article-share')).toBeNull();
    expect(snapshotBody.querySelector('.c-article-sidebar')).toBeNull();
    expect(snapshotBody.querySelector('.c-footer')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });

  it('缺作者链接与 time 节点时从 meta citation_author / citation_publication_date 回退全部作者与日期', async () => {
    const article = expectArticle(
      await extractResearch(
        buildNaturePage({ omitAuthorLinks: true, omitTime: true }),
        RESEARCH_URLS.nature,
      ),
    );
    expect(article.author).toBe(NATURE_AUTHORS);
    expect(article.published_at).toBe(NATURE_PUBLISHED);
    expect(article.markdown).toContain('合成摘要');
  });
});

describe('维基百科条目页', () => {
  it('标题/日期/信息框/代码/表格/参考文献 DOI 保留，编辑链接/导航框/分类隔离', async () => {
    const article = expectArticle(
      await extractResearch(buildWikipediaPage(), RESEARCH_URLS.wikipedia),
    );
    expect(article.title).toBe(WIKI_TITLE);
    expect(article.author).toBeNull();
    expect(article.published_at).toBe(WIKI_PUBLISHED);
    expect(article.markdown).toContain('网页抓取是自动收集网页内容的技术');
    expect(article.markdown).toContain('历史');
    expect(article.markdown).toContain('示例抓取流程');
    expect(article.markdown).toContain('import requests');
    expect(article.markdown).toContain('response = requests.get("https://example.com")');
    expect(article.markdown).toContain('常见工具');
    expect(article.markdown).toContain(WIKI_DOI);
    expect(article.markdown).toContain('示例工具');
    expectAbsent(article.markdown, [
      '[编辑]',
      '导航框噪音',
      '分类：网页技术',
      '隐私政策',
      '导航侧栏',
      '工具侧栏',
    ]);
    expect(article.inlineImages).toEqual([WIKI_IMAGE]);
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain(WIKI_TITLE);
    expect(snapshot).toContain(WIKI_DOI);
    const snapshotBody = snapshotOf(snapshot).body;
    expect(snapshotBody.querySelector('.vector-header')).toBeNull();
    expect(snapshotBody.querySelector('.navbox')).toBeNull();
    expect(snapshotBody.querySelector('#catlinks')).toBeNull();
    expect(snapshotBody.querySelector('#footer')).toBeNull();
    expect(snapshotBody.querySelector('.mw-editsection')).toBeNull();
    expectImagesListed(snapshot, article.inlineImages);
  });
});
