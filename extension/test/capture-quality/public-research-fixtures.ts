/**
 * 科研 / 数据 / 政府门户剪藏质量离线样本（全部合成、去隐私化，不访问网络）。
 *
 * 站点结构、类名与懒加载形态参考公开页面采样；文本 / 作者 / 图片 / DOI 全部
 * 使用 alice / bob / example 占位，不内嵌真实页面、私人内容或凭据。
 */

function doc(title: string, head: string, body: string, htmlAttrs = 'lang="zh-CN"'): string {
  return `<!doctype html>
<html ${htmlAttrs}><head>
<meta charset="utf-8">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const RESEARCH_URLS = {
  nlr: 'https://data.nlr.gov/submissions/45',
  arxivAbs: 'https://arxiv.org/abs/2601.00001',
  arxivHtml: 'https://arxiv.org/html/2601.00001',
  nature: 'https://www.nature.com/articles/s41586-026-00001-0',
  wikipedia: 'https://en.wikipedia.org/wiki/Web_scraping',
} as const;

/* ------------------------------------------------------------------ */
/* data.nlr.gov/submissions/45：政府数据提交页 + 打印样式压窄回归夹具   */
/* ------------------------------------------------------------------ */

export const NLR_TITLE = '示例数据集：2026 年城市空气质量年度统计';
export const NLR_AUTHOR = 'alice';
export const NLR_PUBLISHED = '2026-12-01';
export const NLR_DOI = '10.5555/example.2026.001';
export const NLR_IMAGE_1 = 'https://cdn.data.nlr.gov/example/air-quality-chart.png';
export const NLR_IMAGE_2 = 'https://cdn.data.nlr.gov/example/city-map.png';

export const NLR_TABLE_ROWS: ReadonlyArray<readonly [string, string, string, string]> = [
  ['城市', 'PM2.5', 'PM10', 'AQI'],
  ['示例市甲', '32', '58', '45'],
  ['示例市乙', '41', '67', '56'],
  ['示例市丙', '28', '49', '39'],
  ['示例市丁', '36', '61', '50'],
  ['示例市戊', '25', '43', '35'],
];

export function buildNlrSubmissionPage(): string {
  const rows = NLR_TABLE_ROWS.map(
    (cells, index) =>
      `<tr>${cells
        .map((cell) => (index === 0 ? `<th>${cell}</th>` : `<td>${cell}</td>`))
        .join('')}</tr>`,
  ).join('\n');
  return doc(
    `${NLR_TITLE} - 国家数据开放平台`,
    `<meta name="description" content="示例数据提交：城市空气质量年度统计。">
<meta name="author" content="alice">
<style id="nlr-screen-style">
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; }
  body { font-family: "Noto Sans SC", "Microsoft YaHei", sans-serif; color: #1f2328; background: #f5f7fa; }
  .site-header { background: #ffffff; border-bottom: 1px solid #e6e8eb; }
  .page-shell { max-width: 1200px; margin: 0 auto; padding: 0 24px; }
  .site-nav a { margin-right: 16px; color: #475467; text-decoration: none; }
  .submission-layout { display: flex; gap: 24px; max-width: 1200px; margin: 0 auto; padding: 24px; align-items: flex-start; }
  .submission-main { flex: 1 1 auto; min-width: 0; max-width: 860px; margin: 0 auto; padding: 32px; background: #ffffff; border-radius: 8px; }
  .submission-sidebar { flex: 0 0 260px; width: 260px; padding: 16px; background: #ffffff; border-radius: 8px; }
  .submission-title { margin: 0 0 12px; font-size: 28px; line-height: 1.35; }
  .submission-meta { display: flex; flex-wrap: wrap; gap: 12px; color: #667085; font-size: 14px; }
  .submission-tags { margin: 12px 0 20px; }
  .submission-tags .tag { display: inline-block; margin-right: 8px; padding: 2px 10px; border-radius: 999px; background: #eef4ff; color: #1d4ed8; font-size: 13px; }
  .data-table { width: 100%; border-collapse: collapse; margin: 16px 0; }
  .data-table th, .data-table td { border: 1px solid #d0d5dd; padding: 8px 10px; text-align: left; }
  .submission-figure img { max-width: 100%; height: auto; }
  .site-footer { padding: 24px; text-align: center; color: #667085; }
</style>
<style id="nlr-print-style" media="print">
  /* 打印时压窄版面；屏幕态绝不能生效，否则网页快照会被压成窄条。 */
  body { width: 680px; margin: 0; background: #ffffff; }
  .site-header, .site-footer, .submission-sidebar, .submission-toolbar { display: none; }
  .submission-layout { display: block; max-width: none; padding: 0; }
  .submission-main { max-width: 480px; margin: 0; padding: 0; border-radius: 0; }
  .print-scope-marker { background-color: rgb(220, 38, 38); }
</style>`,
    `<header class="site-header">
  <div class="page-shell"><nav class="site-nav"><a href="/">首页</a><a href="/datasets">数据集</a><a href="/submissions">数据提交</a></nav></div>
</header>
<div class="submission-toolbar">分享 · 打印 · 下载</div>
<div class="submission-layout">
  <main class="submission-main" id="main-content">
    <article class="submission-detail">
      <h1 class="submission-title">${NLR_TITLE}</h1>
      <div class="submission-meta">
        <span class="meta-author">作者：${NLR_AUTHOR}</span>
        <time class="meta-date" datetime="${NLR_PUBLISHED}">${NLR_PUBLISHED}</time>
        <span class="meta-org">提交机构：示例数据研究院</span>
      </div>
      <div class="submission-tags"><a class="tag" href="/tags/env">环境</a><a class="tag" href="/tags/air">空气质量</a><a class="tag" href="/tags/open">开放数据</a></div>
      <div class="submission-body">
        <p>摘要：本数据提交汇总 2026 年示例城市空气质量年度统计结果。</p>
        <h2>字段说明</h2>
        <p>关键词：空气质量、PM2.5、开放数据；引用本文请注明 DOI。</p>
        <table class="data-table">
          <caption>表 1：示例城市空气质量统计</caption>
          <tbody>${rows}</tbody>
        </table>
        <figure class="submission-figure">
          <img src="${NLR_IMAGE_1}" alt="年度空气质量统计图" width="720" height="360">
          <figcaption>图 1：年度统计示例，来源示例数据研究院。</figcaption>
        </figure>
        <figure class="submission-figure">
          <img src="data:image/svg+xml,%3Csvg%3E%3C/svg%3E" data-original="${NLR_IMAGE_2}" alt="示例城市分布图" width="720" height="360">
          <figcaption>图 2：示例城市分布。</figcaption>
        </figure>
        <p class="print-scope-marker">屏幕态颜色标记：这个节点只允许在打印介质变红。</p>
        <h2>引用与许可</h2>
        <p>DOI：<a href="https://doi.org/${NLR_DOI}">${NLR_DOI}</a>；许可：CC BY 4.0。</p>
      </div>
      <div class="submission-related"><h2>相关推荐</h2><a href="/submissions/99">其他示例数据集</a></div>
      <div class="submission-comments">示例评论不应进入正文</div>
    </article>
  </main>
  <aside class="submission-sidebar">
    <h2>数据集信息</h2>
    <p>下载次数：128</p>
    <p>更新日期：${NLR_PUBLISHED}</p>
  </aside>
</div>
<footer class="site-footer">国家数据开放平台示例页脚</footer>`,
  );
}

/* ------------------------------------------------------------------ */
/* data.nlr.gov/submissions/45：真实 NLR Data Catalog（Drupal 11）结构   */
/* ------------------------------------------------------------------ */

export const NLR_CATALOG_TITLE = '示例数据集：2026 年城市空气质量年度统计';
export const NLR_CATALOG_AUTHORS = 'Alice Chen, Bob Jones';
export const NLR_CATALOG_PUBLISHED = '2016-05-02';
export const NLR_CATALOG_RESOURCE_ROWS: ReadonlyArray<readonly [string, string, string, string]> = [
  ['示例报告.pdf', '2.1 MB', 'Data', '年度统计报告说明'],
  ['示例采样.zip', '18.4 MB', 'Archive', '原始采样记录压缩包'],
  ['示例地图.zip', '7.9 MB', 'Archive', '城市分布与站点地图'],
];
export const NLR_CATALOG_KEYWORDS = ['GRC', 'NWTC', 'Gearbox', 'Testing'] as const;

export function buildNlrCatalogPage(): string {
  const rows = NLR_CATALOG_RESOURCE_ROWS.map(
    ([name, size, type, description]) => `<tr>
      <td class="resource-name"><a href="https://data.nlr.gov/system/files/45/${encodeURIComponent(name)}">${name}</a></td>
      <td class="resource-size">${size}</td>
      <td class="resource-type">${type}</td>
      <td class="resource-description">${description}</td>
      <td class="resource-history"><button type="button" class="btn btn-info btn-sm" data-bs-toggle="modal" data-bs-target="#modal-1">版本</button></td>
    </tr>`,
  ).join('\n');
  const keywordItems = NLR_CATALOG_KEYWORDS.map(
    (keyword) => `<div class="field__item"><a href="/keywords/${keyword.toLowerCase()}">${keyword}</a></div>`,
  ).join('');
  return doc(
    `${NLR_CATALOG_TITLE} | NLR Data Catalog`,
    `<style id="nlr-catalog-screen">
  body { margin: 0; font-family: "Noto Sans", sans-serif; }
  .dataset-content { max-width: 860px; margin: 0 auto; }
  .resource-table { width: 100%; border-collapse: collapse; }
  .resource-table th, .resource-table td { border: 1px solid #d0d5dd; padding: 8px; }
</style>
<style id="nlr-catalog-print" media="print">
  body { width: 640px; margin: 0; }
  .dataset-content { max-width: 420px; }
  .site-header, .site-footer { display: none; }
</style>`,
    `<header class="site-header">
  <div class="brand">NLR Data Catalog</div>
  <nav class="main-navigation" aria-label="Main navigation"><a href="/">Home</a><a href="/browse">Browse</a><a href="/search">Search</a><a href="/faqs">FAQs</a></nav>
  <div class="user-menu">User account menu · Log in</div>
</header>
<div class="page-title-block"><h1 class="title"><span class="field field--name-title field--type-string field--label-hidden">${NLR_CATALOG_TITLE}</span></h1></div>
<article about="/submissions/45" class="node node--type-dataset node--view-mode-full clearfix">
  <header class="node__header"></header>
  <div class="node__content clearfix">
    <div class="clearfix text-formatted field field--name-field-html-description field--type-text-long field--label-hidden field__item">
      <p>示例摘要：本数据集汇总 2026 年示例城市空气质量年度统计结果。</p>
      <figure class="dataset-figure">
        <img src="${NLR_IMAGE_1}" alt="年度空气质量统计图" width="720" height="360">
        <figcaption>图 1：示例城市空气质量年度统计。</figcaption>
      </figure>
    </div>
    <div class="field field--name-field-data-resource field--type-entity-reference-revisions field--label-hidden field__items">
      <div class="field__item">
        <div class="field--name-field-data-resource">
          <div class="field--label">17 Data Resources</div>
          <div class="table-responsive">
            <table class="resource-table responsive-enabled table table-hover table-striped">
              <thead><tr><th class="resource-name">Name</th><th class="resource-size">Size</th><th class="resource-type">Type</th><th class="resource-description">Resource Description</th><th class="resource-history">History</th></tr></thead>
              <tbody>${rows}</tbody>
            </table>
          </div>
        </div>
        <div class="modal--data-resource modal fade" id="modal-1" tabindex="-1" aria-hidden="true">
          <div class="modal-dialog modal-lg"><div class="modal-content">
            <div class="modal-header"><div class="modal-title">Data resource version history</div><button type="button" class="close">×</button></div>
            <div class="modal-body">
              <p>版本历史弹窗不应进入正文。</p>
              <table><thead><tr><th>Version</th><th>Name</th></tr></thead><tbody><tr><td>1</td><td>示例报告.pdf</td></tr></tbody></table>
            </div>
          </div></div>
        </div>
      </div>
    </div>
    <div class="field field--name-field-keywords field--type-entity-reference field--label-above">
      <div class="field__label">Keywords</div>
      <div class="field__items">${keywordItems}</div>
    </div>
    <div class="field field--name-submitted">
      <div class="field--label">Submitted</div>
      <div class="submitted-date"><span class="month">•&nbsp; May &nbsp;•</span> <span class="number">02</span> <span class="year">2016</span></div>
      <div class="submitted-contact">
        <div class="submitted-contact-meta-item"><a href="mailto:alice@example.org">alice@example.org</a></div>
        <div class="submitted-contact-meta-item">303.555.0100</div>
      </div>
    </div>
    <div class="field field--name-field-author-information field--type-entity-reference-revisions field--label-above">
      <div class="field__label">Author Information</div>
      <div class="field__items">
        <div class="field__item"><div class="paragraph paragraph--type--author paragraph--view-mode--default">Alice Chen, Example Research Institute</div></div>
        <div class="field__item"><div class="paragraph paragraph--type--author paragraph--view-mode--default">Bob Jones, Example Research Institute</div></div>
      </div>
    </div>
    <div class="field field--name-cite-this-dataset">
      <div class="field--label">Cite This Dataset</div>
      <blockquote>
        <span>Chen, Alice, and Bob Jones.</span>
        <span>2016.</span>
        <span>"示例数据集：2026 年城市空气质量年度统计."</span>
        <span>NLR Data Catalog. Golden, CO: National Laboratory of the Rockies.</span>
        <span>Last updated: May 22, 2026.</span>
        <span>DOI: ${NLR_DOI}.</span>
      </blockquote>
    </div>
    <div class="field field--name-about-this-dataset">
      <div class="field__label">About This Dataset</div>
      <div class="field__item"><div class="field__label">Status</div><div class="field__item">Public</div></div>
      <div class="field__item"><div class="field__label">License</div><div class="field__item">CC BY 4.0</div></div>
    </div>
  </div>
</article>
<footer class="site-footer">NLR Data Catalog footer 示例页脚</footer>`,
    'lang="en"',
  );
}

/* ------------------------------------------------------------------ */
/* arXiv：真实 /abs/ 摘要页 + /html/ ar5iv 风格全文                      */
/* ------------------------------------------------------------------ */

export const ARXIV_TITLE = '示例论文：可复现的剪藏排版';
export const ARXIV_ABS_TITLE = '示例预印本：从 abs 摘要页提取元数据与正文';
export const ARXIV_AUTHORS = 'Alice, Bob';
export const ARXIV_DATE = '2026-12-01';
export const ARXIV_DOI = '10.48550/arXiv.2601.00001';
export const ARXIV_FIGURE = 'https://arxiv.org/html/2601.00001/example-fig1.png';
export const ARXIV_ABS_TEXT =
  '这是真实的 abs 页摘要正文：覆盖问题定义、方法与结论，必须完整保留。';
export const ARXIV_ABS_COMMENTS = '12 pages, 3 figures';
export const ARXIV_ABS_SUBJECT = 'Computational Linguistics (cs.CL)';

export function buildArxivPage(): string {
  return doc(
    `[2601.00001] ${ARXIV_TITLE}`,
    `<meta name="citation_title" content="${ARXIV_TITLE}">
<meta name="citation_author" content="Alice">
<meta name="citation_author" content="Bob">
<meta name="citation_date" content="2026/12/01">
<meta name="citation_doi" content="${ARXIV_DOI}">`,
    `<header class="arxiv-header"><nav><a href="/">Back to arXiv</a></nav></header>
<div class="arxiv-banner">HTML conversions sometimes display errors due to content that did not convert correctly from the source.</div>
<article class="ltx_document">
  <h1 class="ltx_title ltx_title_document">${ARXIV_TITLE}</h1>
  <div class="ltx_authors">
    <span class="ltx_personname">Alice</span>
    <span class="ltx_personname">Bob</span>
  </div>
  <div class="ltx_dates">Submitted on 1 Dec 2026</div>
  <div class="ltx_doi">DOI: <a href="https://doi.org/${ARXIV_DOI}">${ARXIV_DOI}</a></div>
  <div class="ltx_abstract">
    <h6 class="ltx_title ltx_title_abstract">Abstract</h6>
    <p class="ltx_p">本文给出合成摘要：在离线样本中验证标题、正文、代码缩进、表格与引用均不丢失。</p>
  </div>
  <section class="ltx_section" id="S1">
    <h2 class="ltx_title ltx_title_section">1 引言</h2>
    <div class="ltx_para"><p class="ltx_p">第一段正文，说明可复现剪藏流程。</p></div>
    <figure class="ltx_figure">
      <img src="${ARXIV_FIGURE}" alt="示例架构图" width="640" height="320">
      <figcaption class="ltx_caption">图 1：示例架构流程。</figcaption>
    </figure>
    <figure class="ltx_table">
      <figcaption>表 1：示例参数表</figcaption>
      <table class="ltx_tabular">
        <thead><tr><th>参数</th><th>取值</th><th>说明</th></tr></thead>
        <tbody><tr><td>batch</td><td>4</td><td>批大小</td></tr><tr><td>lr</td><td>0.01</td><td>学习率</td></tr></tbody>
      </table>
    </figure>
    <div class="ltx_listing">
      <pre class="ltx_verbatim"><code>for i in range(3):
    print(i)</code></pre>
    </div>
  </section>
  <section class="ltx_bibliography" id="bib">
    <h2 class="ltx_title ltx_title_bibliography">References</h2>
    <ul class="ltx_biblist">
      <li class="ltx_bibitem"><span class="ltx_bibblock">Alice and Bob. Example Paper on Durable Clipping. arXiv:2601.00002.</span> <a href="https://doi.org/10.1000/example.ref">https://doi.org/10.1000/example.ref</a></li>
    </ul>
  </section>
</article>
<footer class="arxiv-footer"><p>About arXiv · 示例页脚</p></footer>`,
    'lang="en"',
  );
}

/** 真实 arXiv `/abs/<id>` 页面结构：标题/作者/摘要/Subjects/DOI 都在 abs 区与 meta 里。 */
export function buildArxivAbsPage(options: { omitAuthorLinks?: boolean } = {}): string {
  const authors = options.omitAuthorLinks
    ? ''
    : `<div class="authors"><span class="descriptor">Authors:</span><a href="/search?searchtype=author&amp;query=Alice">Alice</a>, <a href="/search?searchtype=author&amp;query=Bob">Bob</a></div>`;
  return doc(
    `[2601.00001] ${ARXIV_ABS_TITLE}`,
    `<meta name="citation_title" content="${ARXIV_ABS_TITLE}">
<meta name="citation_author" content="Alice">
<meta name="citation_author" content="Bob">
<meta name="citation_date" content="2026/12/01">
<meta name="citation_doi" content="${ARXIV_DOI}">
<meta name="citation_abstract" content="${ARXIV_ABS_TEXT}">`,
    `<header class="arxiv-header"><nav><a href="/">Back to arXiv</a></nav></header>
<div id="abs-outer">
  <div class="extra-services">
    <h2>Download</h2>
    <a href="/pdf/2601.00001">Download PDF</a>
    <a href="/format/2601.00001">Other Formats</a>
    <div class="abs-license">License: CC BY 4.0</div>
  </div>
  <div class="leftcolumn">
    <div class="arxiv-identifier">arXiv:2601.00001 [cs.CL]</div>
    <h1 class="title mathjax"><span class="descriptor">Title:</span>${ARXIV_ABS_TITLE}</h1>
    ${authors}
    <div class="dateline">Submitted on 1 Dec 2026</div>
    <blockquote class="abstract mathjax">
      <span class="descriptor">Abstract:</span>${ARXIV_ABS_TEXT}
    </blockquote>
    <div class="metatable">
      <table class="tablecell">
        <tbody>
          <tr><td class="tablecell label">Comments:</td><td class="tablecell comments">${ARXIV_ABS_COMMENTS}</td></tr>
          <tr><td class="tablecell label">Subjects:</td><td class="tablecell subjects"><span class="primary-subject">${ARXIV_ABS_SUBJECT}</span></td></tr>
          <tr><td class="tablecell label">Cite as:</td><td class="tablecell arxiv-identifier">arXiv:2601.00001 [cs.CL]</td></tr>
          <tr><td class="tablecell label">DOI:</td><td class="tablecell doi"><a href="https://doi.org/${ARXIV_DOI}">${ARXIV_DOI}</a></td></tr>
        </tbody>
      </table>
    </div>
    <div class="submission-history">
      <h2>Submission history</h2>
      <p>From: Alice [view email]</p>
      <p>[v1] Thu, 1 Dec 2026 08:00:00 UTC (1,024 KB)</p>
    </div>
  </div>
</div>
<footer class="arxiv-footer"><p>About arXiv · 示例页脚</p></footer>`,
    'lang="en"',
  );
}

/* ------------------------------------------------------------------ */
/* Nature 论文页                                                       */
/* ------------------------------------------------------------------ */

/* ------------------------------------------------------------------ */
/* arXiv：作者合并规范化去重回归（真实页可见全名 + meta Last, First）     */
/* ------------------------------------------------------------------ */

export const ARXIV_DUP_FULL_AUTHORS = [
  'Alice Smith',
  'Bob Jones',
  'Carol Lee',
  'Dave Kim',
  'Erin Wu',
  'Frank Lin',
  'Grace Park',
  'Henry Zhao',
] as const;
export const ARXIV_DUP_FULL_AUTHOR_LIST = ARXIV_DUP_FULL_AUTHORS.join(', ');
export const ARXIV_DUP_META_AUTHORS = [
  'Smith, Alice',
  'Jones, Bob',
  'Lee, Carol',
  'Kim, Dave',
  'Wu, Erin',
  'Lin, Frank',
  'Park, Grace',
  'Zhao, Henry',
] as const;

export function buildArxivDuplicateAuthorsPage(): string {
  const links = ARXIV_DUP_FULL_AUTHORS.map(
    (name) => `<a href="/search/?searchtype=author&amp;query=${encodeURIComponent(name)}">${name}</a>`,
  ).join(', ');
  const metas = ARXIV_DUP_META_AUTHORS.map(
    (name) => `<meta name="citation_author" content="${name}">`,
  ).join('\n');
  return doc(
    `[2601.00002] ${ARXIV_ABS_TITLE}`,
    `<meta name="citation_title" content="${ARXIV_ABS_TITLE}">
${metas}
<meta name="citation_date" content="2026/12/01">`,
    `<header class="arxiv-header"><nav><a href="/">Back to arXiv</a></nav></header>
<div class="leftcolumn">
  <h1 class="title mathjax">Title: ${ARXIV_ABS_TITLE}</h1>
  <div class="authors">Authors: ${links}</div>
  <blockquote class="abstract">Abstract: ${ARXIV_ABS_TEXT}</blockquote>
  <div class="submission-history">Submission history 噪声不应进入正文</div>
</div>
<footer class="arxiv-footer">About arXiv 示例页脚</footer>`,
    'lang="en"',
  );
}

export const NATURE_TITLE = '示例论文：真实网页的快照保真';
export const NATURE_AUTHORS = 'Alice, Bob';
export const NATURE_PUBLISHED = '2026-12-01';
export const NATURE_DOI = '10.1038/s41586-026-00001-0';
export const NATURE_FIGURE =
  'https://media.springernature.com/full/springer-static/image/art%3Aexample/fig1.png';

export function buildNaturePage(options: { omitAuthorLinks?: boolean; omitTime?: boolean } = {}): string {
  const authorList = options.omitAuthorLinks
    ? ''
    : `<ul class="c-article-author-list">
      <li class="c-article-author-list__item"><a data-test="author-name" href="/alice">Alice</a></li>
      <li class="c-article-author-list__item"><a data-test="author-name" href="/bob">Bob</a></li>
    </ul>`;
  const timeEl = options.omitTime
    ? ''
    : `<time datetime="${NATURE_PUBLISHED}T08:00:00Z">Published: 01 December 2026</time>`;
  return doc(
    `${NATURE_TITLE} | Nature`,
    `<meta name="citation_title" content="${NATURE_TITLE}">
<meta name="citation_author" content="Alice">
<meta name="citation_author" content="Bob">
<meta name="citation_publication_date" content="2026/12/01">
<meta name="citation_doi" content="${NATURE_DOI}">
<style>
  .c-article-main { max-width: 760px; margin: 0 auto; padding: 24px; }
  .c-article-body { max-width: 720px; }
</style>`,
    `<header class="c-header"><nav><a href="/">Explore content</a><a href="/articles">Articles</a></nav></header>
<div class="c-article-share">Share this article</div>
<main class="c-article-main">
  <article class="c-article">
    <h1 class="c-article-title">${NATURE_TITLE}</h1>
    ${authorList}
    <div class="c-article-info">
      ${timeEl}
      <a data-test="doi" href="https://doi.org/${NATURE_DOI}">https://doi.org/${NATURE_DOI}</a>
    </div>
    <div class="c-article-body">
      <section data-title="Abstract" id="Abs1-section">
        <h2 class="c-article-section__title">Abstract</h2>
        <div class="c-article-section__content" id="Abs1-content"><p>合成摘要：在离线样本中验证期刊论文的版面与引用信息。</p></div>
      </section>
      <section data-title="Introduction" id="Sec1-section">
        <h2 class="c-article-section__title">Introduction</h2>
        <div class="c-article-section__content">
          <p>正文第一段：期刊页面常包含作者列表、图注、表格与参考文献。</p>
          <ul><li>要点一：保留标题与作者</li><li>要点二：保留图表与 DOI 引用</li></ul>
          <figure data-test="figure">
            <img src="${NATURE_FIGURE}" alt="Figure 1" width="680" height="340">
            <figcaption>Fig. 1: 示例图注，说明真实网页排版。</figcaption>
          </figure>
          <table data-test="table">
            <caption>Table 1 示例实验参数</caption>
            <thead><tr><th>样本</th><th>数量</th></tr></thead>
            <tbody><tr><td>离线样本</td><td>17</td></tr><tr><td>特殊工况</td><td>4</td></tr></tbody>
          </table>
          <pre><code class="language-python">def snapshot_layout(width):
    return width * 0.5</code></pre>
        </div>
      </section>
      <section data-title="References" id="Bib1-section">
        <h2 class="c-article-section__title">References</h2>
        <ol class="c-article-references">
          <li class="c-article-references__item">Alice et al. Example reference for offline clipping. <a href="https://doi.org/10.1000/example.nature.ref">https://doi.org/10.1000/example.nature.ref</a></li>
        </ol>
      </section>
      <section data-title="Cite this article" id="cite-this-article">
        <h2 class="c-article-section__title">Cite this article</h2>
        <p>Alice &amp; Bob. ${NATURE_TITLE}. <em>Nature</em> (2026). DOI: <a href="https://doi.org/${NATURE_DOI}">${NATURE_DOI}</a></p>
      </section>
      <div class="c-article-related">Related subjects: 示例推荐文章</div>
    </div>
  </article>
</main>
<aside class="c-article-sidebar">Recommended articles</aside>
<footer class="c-footer">Nature footer 示例</footer>`,
    'lang="en"',
  );
}

/* ------------------------------------------------------------------ */
/* 维基百科条目页（Vector 2022 布局）                                  */
/* ------------------------------------------------------------------ */

export const WIKI_TITLE = '网页抓取';
export const WIKI_PUBLISHED = '2026-12-01';
export const WIKI_IMAGE = 'https://upload.wikimedia.org/wikipedia/commons/example/crawler.png';
export const WIKI_DOI = '10.1000/example.wiki.ref';

export function buildWikipediaPage(): string {
  return doc(
    `${WIKI_TITLE} - 维基百科，自由的百科全书`,
    `<meta property="og:title" content="${WIKI_TITLE}">
<meta property="article:modified_time" content="${WIKI_PUBLISHED}T08:00:00Z">`,
    `<header class="vector-header"><nav><a href="/wiki/Main_Page">首页</a><a href="/wiki/Special:Random">随机条目</a></nav></header>
<div class="vector-column-start"><aside class="vector-main-menu">导航侧栏：参与贡献</aside></div>
<main id="content">
  <h1 id="firstHeading" class="firstHeading">${WIKI_TITLE}</h1>
  <div id="bodyContent"><div id="mw-content-text">
    <div class="mw-parser-output">
      <table class="infobox">
        <caption>${WIKI_TITLE}</caption>
        <tbody><tr><th>类型</th><td>自动化程序</td></tr><tr><th>常见语言</th><td>Python</td></tr></tbody>
      </table>
      <p>网页抓取是自动收集网页内容的技术。<sup id="cite_ref-1" class="reference"><a href="#cite_note-1">[1]</a></sup></p>
      <div class="mw-heading mw-heading2"><h2 id="History">历史</h2><span class="mw-editsection"><a href="/edit">[编辑]</a></span></div>
      <p>早期爬虫程序主要用于索引公开网页。</p>
      <figure class="mw-default-size">
        <img src="${WIKI_IMAGE}" alt="示例抓取流程" width="640" height="320">
        <figcaption>示例抓取流程：请求、解析、存储。</figcaption>
      </figure>
      <pre class="mw-code"><code>import requests
response = requests.get("https://example.com")</code></pre>
      <table class="wikitable">
        <caption>常见工具</caption>
        <thead><tr><th>名称</th><th>用途</th></tr></thead>
        <tbody><tr><td>示例工具</td><td>抓取与解析</td></tr><tr><td>示例库</td><td>HTML 解析</td></tr></tbody>
      </table>
      <div class="mw-heading mw-heading2"><h2 id="References">参考资料</h2></div>
      <ol class="references">
        <li id="cite_note-1"><a href="#cite_ref-1">^</a> <a href="https://doi.org/${WIKI_DOI}">示例文献. doi:${WIKI_DOI}</a></li>
      </ol>
      <div class="navbox">导航框噪音不应进入正文</div>
    </div>
  </div></div>
  <div id="catlinks">分类：网页技术</div>
</main>
<div class="vector-column-end">工具侧栏</div>
<footer id="footer">隐私政策 · 关于维基百科</footer>`,
  );
}
