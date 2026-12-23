// @vitest-environment jsdom
/**
 * 通用标准层元数据提取（v0.1.9）：JSON-LD（Dataset / ScholarlyArticle / Article）、
 * meta keywords / article:tag、rel=tag、语义关键词区块与引用信息。
 *
 * 断言全部落盘在 Markdown 里（可被全文搜索 / 导出 / 复制给 Agent），快照也带对应结构；
 * 无关导航、推荐流与侧栏不得混入，且不改写或依赖侧栏标签系统。
 */
import { describe, expect, it } from 'vitest';
import { extractArticleFromHtml } from '../src/lib/article';
import { buildExtractedArticlePayload } from '../src/lib/payload';
import { enhanceSnapshotHtml } from '../src/lib/articleMetaFormat';

const PAGE_URL = 'https://data.example.gov/dataset/turbine-gearbox-test';
const PAGE_TITLE = '变速箱可靠性协作第三阶段变速箱 2 测试 | 示例数据目录';

function page(head: string, body: string): string {
  return `<!doctype html>
<html lang="zh"><head>
<meta charset="utf-8">
<title>${PAGE_TITLE}</title>
${head}
</head><body>
<nav>站点导航噪音：首页 分类 帮助</nav>
${body}
<aside>相关推荐噪音：你可能还喜欢别的内容</aside>
<footer>页脚版权噪音</footer>
</body></html>`;
}

const DATASET_LD = JSON.stringify({
  '@context': 'https://schema.org',
  '@graph': [
    { '@type': 'WebPage', name: '页面外壳', url: PAGE_URL },
    {
      '@type': 'Dataset',
      name: '变速箱可靠性协作第三阶段变速箱 2 测试',
      description: '示例数据集说明。',
      author: [
        {
          '@type': 'Person',
          name: '乔纳森·凯勒',
          affiliation: { '@type': 'Organization', name: '国家可再生能源实验室' },
        },
        {
          '@type': 'Person',
          name: '沃伦·罗布',
          affiliation: { '@type': 'Organization', name: '国家可再生能源实验室' },
        },
      ],
      keywords: [
        'GRC',
        '西北贸易中心',
        '科罗拉多州',
        '博尔德',
        '涡轮机',
        '变速箱',
        '测试',
        '造型',
        '测功机',
        '分析',
        '疲劳',
        '可靠性',
      ],
      datePublished: '2016-02-02',
      dateModified: '2026-05-22',
      identifier: [
        { '@type': 'PropertyValue', propertyID: 'DOI', value: '10.7799/1254154' },
        { '@type': 'PropertyValue', propertyID: 'other', value: 'NLR-0001' },
      ],
      publisher: { '@type': 'Organization', name: 'NLR 数据目录' },
    },
  ],
});

const DATASET_BODY = `
<main>
  <article>
    <h1>变速箱可靠性协作第三阶段变速箱 2 测试</h1>
    <p>已提交：2016 年 2 月</p>
    <p>本数据集记录了变速箱可靠性测试的原始测功机数据与疲劳分析结果，用于验证传动系统在长期负载下的可靠性表现。第二段继续补充正文长度，确保正文提取稳定。</p>
    <section class="dataset-keywords">
      <h2>关键词</h2>
      <div class="keyword-list">
        <a href="/keywords/grc">GRC</a>
        <a href="/keywords/nwtc">西北贸易中心</a>
        <a href="/keywords/co">科罗拉多州</a>
      </div>
    </section>
    <section class="dataset-authors">
      <h2>作者信息</h2>
      <p>乔纳森·凯勒，国家可再生能源实验室</p>
      <p>沃伦·罗布，国家可再生能源实验室</p>
    </section>
    <section class="dataset-citation">
      <h2>引用此数据集</h2>
      <blockquote>Keller, Jonathan 和 Wallen Robb. 2016. “变速箱可靠性协作第三阶段变速箱 2 测试”. NLR 数据目录。科罗拉多州戈尔登：落基山国家实验室。最后更新：2026 年 5 月 22 日。DOI：10.7799/1254154。</blockquote>
    </section>
  </article>
</main>`;

function datasetPage(): string {
  return page(
    `<script type="application/ld+json">${DATASET_LD}</script>`,
    DATASET_BODY,
  );
}

describe('通用标准层：JSON-LD Dataset 与来源信息', () => {
  it('Dataset 字段与可见引用落盘 Markdown，关键词 / 引用 / 元信息结构完整且噪音不混入', async () => {
    const result = await extractArticleFromHtml(PAGE_URL, PAGE_TITLE, datasetPage());
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    const md = article.markdown;

    // 标题下方轻元信息行：作者 / 机构 / 提交 / 发布 / 更新
    expect(md).toContain('作者：乔纳森·凯勒、沃伦·罗布');
    expect(md).toContain('机构：国家可再生能源实验室');
    expect(md).toContain('提交：2016-02');
    expect(md).toContain('发布：2016-02-02');
    expect(md).toContain('更新：2026-05-22');
    // 元信息行位于标题之后、正文之前
    expect(md.indexOf('变速箱可靠性协作第三阶段变速箱 2 测试')).toBeLessThan(md.indexOf('作者：乔纳森·凯勒'));
    expect(md.indexOf('作者：乔纳森·凯勒')).toBeLessThan(md.indexOf('本数据集记录了变速箱可靠性测试'));

    // 文末「来源信息」区：关键词微胶囊数据 + 柔和引用块
    expect(md).toContain('## 来源信息');
    expect(md).toContain('**关键词：**');
    for (const keyword of ['GRC', '西北贸易中心', '科罗拉多州', '博尔德', '涡轮机', '变速箱', '测功机', '可靠性']) {
      expect(md).toContain(keyword);
    }
    expect(md).toContain('**引用此数据集**');
    expect(md).toContain('Keller, Jonathan 和 Wallen Robb. 2016.');
    expect(md).toContain('DOI：10.7799/1254154');

    // 关键词 / 引用在来源信息区，不在正文中段
    expect(md.indexOf('**关键词：**')).toBeGreaterThan(md.indexOf('本数据集记录了变速箱可靠性测试'));
    expect(md.indexOf('**引用此数据集**')).toBeGreaterThan(md.indexOf('**关键词：**'));

    // 无关导航 / 推荐 / 页脚不混入
    for (const noise of ['站点导航噪音', '相关推荐噪音', '页脚版权噪音']) {
      expect(md).not.toContain(noise);
    }

    // article 元数据回填且不触碰侧栏标签系统（payload.tags 保持未设置）
    expect(article.author).toContain('乔纳森·凯勒');
    expect(article.published_at).toBe('2016-02-02');
    const payload = buildExtractedArticlePayload(article, { url: PAGE_URL, title: PAGE_TITLE }, {});
    expect(payload.tags).toBeUndefined();

    // 快照 HTML 带来源信息结构与共享中性色样式，无脚本 / 事件属性
    const snapshot = article.snapshotHtml ?? '';
    expect(snapshot).toContain('data-fullfold-source-info="1"');
    expect(snapshot).toContain('fullfold-keywords');
    expect(snapshot).toContain('fullfold-keyword');
    expect(snapshot).toContain('fullfold-citation');
    expect(snapshot).toContain('10.7799/1254154');
    expect(snapshot).toContain('西北贸易中心');
    expect(snapshot).not.toContain('<script');
    expect(snapshot).not.toContain('onclick');
    const parsed = new DOMParser().parseFromString(snapshot, 'text/html');
    const sourceInfo = parsed.querySelector('section[data-fullfold-source-info="1"]');
    expect(sourceInfo).not.toBeNull();
    expect(sourceInfo?.textContent ?? '').not.toContain('站点导航噪音');
  });

  it('@graph / 数组 / 嵌套字段容错：坏 JSON-LD 不影响后续块与 meta 回退', async () => {
    const head = `
      <meta name="keywords" content="缓存, 分页；游标">
      <meta property="article:tag" content="技术文档">
      <meta property="article:tag" content="性能">
      <script type="application/ld+json">{坏的 JSON-LD，缺少引号}</script>
      <script type="application/ld+json">${DATASET_LD}</script>
      <meta name="citation_doi" content="10.7799/1254154">
    `;
    const result = await extractArticleFromHtml(
      PAGE_URL,
      PAGE_TITLE,
      page(head, DATASET_BODY),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：乔纳森·凯勒');
    expect(md).toContain('**关键词：**');
    // JSON-LD 关键词与 meta 关键词合并后仍覆盖
    expect(md).toContain('GRC');
    expect(md).toContain('缓存');
    expect(md).toContain('游标');
    expect(md).toContain('技术文档');
    expect(md).toContain('**引用此数据集**');
  });
});

const SCHOLARLY_LD = JSON.stringify({
  '@context': 'https://schema.org',
  '@type': 'ScholarlyArticle',
  headline: '示例论文标题',
  author: [
    { '@type': 'Person', name: 'Alice' },
    { '@type': 'Person', name: 'Bob', affiliation: '示例大学' },
  ],
  keywords: '检索增强, 文档解析',
  datePublished: '2025-03-14T08:00:00+08:00',
  dateSubmitted: '2024-12-01',
  dateModified: '2025-06-01T10:00:00Z',
  identifier: { '@type': 'PropertyValue', propertyID: 'DOI', value: '10.1234/example.2025.001' },
  publisher: { '@type': 'Organization', name: '示例期刊' },
});

const SCHOLARLY_BODY = `
<main>
  <article>
    <h1>示例论文标题</h1>
    <p>这是一篇用于验证 ScholarlyArticle 元数据提取与引用构造的示例论文正文段落。第二段继续补充足够篇幅，确保 Defuddle 稳定识别人工正文。</p>
    <p>论文摘要：我们提出了一个可复现的示例方法，并在公开样本上完成了验证。</p>
  </article>
</main>`;

describe('通用标准层：ScholarlyArticle / Article / meta 与 rel=tag', () => {
  it('ScholarlyArticle 数组作者、提交/发布/修改日期、DOI 引用构造完整', async () => {
    const result = await extractArticleFromHtml(
      'https://journal.example.com/articles/1',
      '示例论文标题 - 示例期刊',
      page(
        `<script type="application/ld+json">${SCHOLARLY_LD}</script>`,
        SCHOLARLY_BODY,
      ),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：Alice、Bob');
    expect(md).toContain('机构：示例大学');
    expect(md).toContain('提交：2024-12-01');
    expect(md).toContain('发布：2025-03-14');
    expect(md).toContain('更新：2025-06-01');
    expect(md).toContain('**关键词：**');
    expect(md).toContain('检索增强');
    expect(md).toContain('文档解析');
    expect(md).toContain('**引用本文**');
    expect(md).toContain('10.1234/example.2025.001');
    expect(md).toContain('示例期刊');
    // 摘要正文不被污染
    expect(md).toContain('论文摘要：我们提出了一个可复现的示例方法');
  });

  it('Article 嵌套 mainEntity + meta keywords + article:tag + rel=tag + 语义关键词区块', async () => {
    const head = `
      <meta name="keywords" content="深度阅读, 剪藏">
      <meta property="article:tag" content="知识管理">
      <meta name="article:tag" content="工作流">
      <script type="application/ld+json">${JSON.stringify({
        '@context': 'https://schema.org',
        '@type': 'WebPage',
        mainEntity: {
          '@type': 'Article',
          headline: '示例文章标题',
          author: { '@type': 'Person', name: '张三' },
          datePublished: '2026-10-01',
        },
      })}</script>
    `;
    const body = `
<main>
  <article>
    <h1>示例文章标题</h1>
    <p>示例文章正文第一段，用于验证 Article 的嵌套结构化数据与多种关键词来源合并。第二段继续补充正文长度，确保提取稳定。</p>
    <ul class="tag-list">
      <li><a href="/tags/reading" rel="tag">长文阅读</a></li>
      <li><a href="/tags/notes" rel="tag">笔记法</a></li>
    </ul>
    <div class="keywords-block">
      <h2>Keywords</h2>
      <ul><li>离线优先</li><li>本地存储</li></ul>
    </div>
  </article>
</main>`;
    const result = await extractArticleFromHtml(
      'https://blog.example.com/posts/1',
      '示例文章标题 | 示例博客',
      page(head, body),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：张三');
    expect(md).toContain('发布：2026-10-01');
    for (const keyword of ['深度阅读', '剪藏', '知识管理', '工作流', '长文阅读', '笔记法', '离线优先', '本地存储']) {
      expect(md).toContain(keyword);
    }
    expect(md).toContain('## 来源信息');
    expect(md).toContain('**关键词：**');
    // 无 DOI / 引用数据时不应伪造引用块
    expect(md).not.toContain('**引用');
    // 关键词区块仍在正文之后汇集，不把列表导航误当正文
    expect(md).not.toContain('站点导航噪音');
    expect(md).not.toContain('相关推荐噪音');
  });

  it('缺少 JSON-LD 时安静回退到 meta keywords / article:tag 与语义区块', async () => {
    const head = `
      <meta name="keywords" content="单页应用, 路由">
      <meta property="article:tag" content="前端">
    `;
    const body = `
<main>
  <article>
    <h1>无结构化数据的文章</h1>
    <p>这篇文章没有任何 JSON-LD 结构化数据，只通过 meta 与页面语义区块提供关键词。第二段继续补充正文长度以确保提取稳定。</p>
  </article>
</main>`;
    const result = await extractArticleFromHtml(
      'https://blog.example.com/posts/2',
      '无结构化数据的文章',
      page(head, body),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('**关键词：**');
    expect(md).toContain('单页应用');
    expect(md).toContain('路由');
    expect(md).toContain('前端');
  });
});

describe('通用标准层：GitHub Topics', () => {
  it('GitHub 仓库 topics 进入关键词胶囊，不把导航与推荐混入', async () => {
    const html = page(
      '',
      `
<main>
  <article>
    <h1>alice/fullfold-app</h1>
    <p>本地优先的剪藏与素材管理工具，用于验证 GitHub 仓库页 topics 与 README 正文的提取。第二段继续补充正文长度确保稳定。</p>
    <div class="BorderGrid-row">
      <h2>Topics</h2>
      <div class="topics">
        <a class="topic-tag" href="/topics/rust">rust</a>
        <a class="topic-tag" href="/topics/pkm">pkm</a>
        <a class="topic-tag" href="/topics/markdown">markdown</a>
      </div>
    </div>
  </article>
</main>`,
    );
    const result = await extractArticleFromHtml(
      'https://github.com/alice/fullfold-app',
      'alice/fullfold-app',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('**关键词：**');
    expect(md).toContain('rust');
    expect(md).toContain('pkm');
    expect(md).toContain('markdown');
    expect(md).not.toContain('站点导航噪音');
    expect(md).not.toContain('相关推荐噪音');
    // 快照原文已有 topics 区，不重复追加一份关键词胶囊。
    const snapshot = result.article.snapshotHtml ?? '';
    expect(snapshot).not.toContain('<div class="fullfold-keywords"');
    expect(snapshot).toContain('class="topics"');
  });
});


describe('通用标准层：代码高亮防误提与安全输出', () => {
  it('无元数据且含 hljs 代码高亮 token 的文章不生成来源信息 / 伪关键词', async () => {
    const html = page(
      '',
      `<main><article>
        <h1>普通代码文章</h1>
        <p>这是一篇没有任何关键词元数据的普通文章，只包含一段 Python 示例代码。第二段补充正文长度以确保提取稳定。</p>
        <pre><code class="hljs language-python"><span class="hljs-keyword">const</span> answer = 42;
<span class="hljs-keyword">with</span> open(<span class="hljs-string">"example.csv"</span>) <span class="hljs-keyword">as</span> f:
    print(answer)</code></pre>
        <div class="hljs-keyword">const</div><div class="syntax-keyword">with</div><div class="tok-keyword">as</div>
        <p>代码之后的结尾段落，仍然不应当出现来源信息区或伪关键词。</p>
      </article></main>`,
    );
    const result = await extractArticleFromHtml(
      'https://blog.example.com/posts/plain-code',
      '普通代码文章',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('const');
    expect(md).not.toContain('## 来源信息');
    expect(md).not.toContain('**关键词：**');
    expect(md).not.toContain('Keywords:');
    expect(result.article.snapshotHtml ?? '').not.toContain('fullfold-keywords');
  });

  it('恶意元数据转义为纯文本，快照不注入可执行 HTML / javascript 链接', async () => {
    const ld = JSON.stringify({
      '@context': 'https://schema.org',
      '@type': 'Dataset',
      name: '恶意样本',
      author: { '@type': 'Person', name: 'Alice <img src=x onerror=alert(1)>' },
      keywords: ['[点我](javascript:alert(1))', '<b>粗体</b>', 'A_B*C'],
      citation: '引用正文 <img src=x onerror=alert(1)> [x](javascript:alert(1)) DOI：10.1234/x_y',
      identifier: '10.1234/x_y',
      datePublished: '2026-01-02',
    });
    const html = page(
      `<script type="application/ld+json">${ld}</script>`,
      `<main><article>
        <h1>恶意样本</h1>
        <p>用于验证恶意元数据安全输出的正文段落，确保正文长度足够稳定且不含原始注入。</p>
        <p>第二段正文继续补充长度，说明元数据中的 HTML 与链接只能作为纯文本展示。</p>
      </article></main>`,
    );
    const result = await extractArticleFromHtml(
      'https://blog.example.com/posts/unsafe-meta',
      '恶意样本',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('\\<img');
    expect(md).toContain('\\[点我\\]');
    expect(md).not.toMatch(/(?<!\\)<img/i);
    expect(md).not.toMatch(/(?<!\\)<b>/i);
    expect(md).not.toContain('[点我](javascript:');
    expect(md).toContain('**关键词：**');
    expect(md).toContain('**引用此数据集**');

    const snapshot = result.article.snapshotHtml ?? '';
    const section = snapshot.match(/<section class="fullfold-source-info"[\s\S]*?<\/section>/)?.[0] ?? '';
    expect(section).not.toBe('');
    expect(section).not.toMatch(/<img/i);
    expect(section).not.toMatch(/<b>/i);
    expect(section).not.toContain('<script');
    expect(section).not.toContain('href="javascript:');
    expect(section).not.toMatch(/<[^>]*\sonerror\s*=/i);
    expect(section).toContain('&lt;img');
    expect(section).toContain('[点我](javascript:alert(1))');
  });

  it('畸形 / 超长 / 深层嵌套 JSON-LD 容错且不阻塞后续合法块', async () => {
    const broken = '{"@type":"Dataset","keywords":[' + '1,'.repeat(4000) + ']}';
    const huge = JSON.stringify({
      '@context': 'https://schema.org',
      '@type': 'Article',
      headline: '深层样本',
      author: { '@type': 'Person', name: 'Deep Author' },
      description: 'x'.repeat(200_000),
    });
    let nested: Record<string, unknown> = { '@type': 'Organization', name: '深层组织' };
    for (let i = 0; i < 25; i += 1) {
      nested = { '@type': 'ItemList', itemListElement: nested };
    }
    const html = page(
      `<script type="application/ld+json">${broken}</script>
       <script type="application/ld+json">${huge}</script>
       <script type="application/ld+json">${JSON.stringify({ '@graph': [nested] })}</script>`,
      `<main><article>
        <h1>深层样本</h1>
        <p>用于验证畸形、超长与深层嵌套 JSON-LD 容错的正文段落，仍应正常提取作者与正文。</p>
        <p>第二段继续补充正文长度，确保 Defuddle 稳定识别文章主体内容。</p>
      </article></main>`,
    );
    const result = await extractArticleFromHtml(
      'https://blog.example.com/posts/deep-ld',
      '深层样本',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('作者：Deep Author');
    expect(result.article.markdown).toContain('用于验证畸形、超长与深层嵌套');
  });
});

describe('快照来源信息注入边界', () => {
  it('原文已含关键词 / 引用区时不重复追加来源信息', () => {
    const markdown = [
      '正文段落',
      '',
      '## 来源信息',
      '',
      '**关键词：** GRC · 缓存',
      '',
      '> **引用此数据集**',
      '>',
      '> Example citation. DOI：10.1234/abc.',
    ].join('\n');
    const html = `<!doctype html><html><head><title>t</title></head><body><main>
      <p>原文关键词：GRC 缓存</p>
      <p>Example citation. DOI：10.1234/abc.</p>
    </main></body></html>`;
    const out = enhanceSnapshotHtml(html, markdown, { includeMeta: false });
    expect(out).not.toContain('data-fullfold-source-info="1"');
    expect(out).not.toContain('fullfold-keywords');
    expect(out).not.toContain('fullfold-citation');
  });

  it('原文只有关键词时只补引用块，不重复关键词', () => {
    const markdown = [
      '正文',
      '',
      '## 来源信息',
      '',
      '**关键词：** GRC',
      '',
      '> **引用此数据集**',
      '>',
      '> Example citation. DOI：10.1234/abc.',
    ].join('\n');
    const html = `<!doctype html><html><head><title>t</title></head><body><main><p>关键词：GRC</p></main></body></html>`;
    const out = enhanceSnapshotHtml(html, markdown, { includeMeta: false });
    expect(out).not.toContain('<div class="fullfold-keywords"');
    expect(out).not.toContain('<span class="fullfold-keyword">');
    expect(out).toContain('fullfold-citation');
    expect(out).toContain('10.1234/abc.');
  });

  it('原文内联已有 #话题 时不重复追加话题胶囊，缺失时正常注入', () => {
    const markdown = '正文\n\n## 来源信息\n\n**关键词：** GRC\n\n#rust #pkm';
    const withInline = `<!doctype html><html><body><p>正文带 #rust 与 #pkm</p></body></html>`;
    const outExisting = enhanceSnapshotHtml(withInline, markdown, { includeMeta: false });
    const parsedExisting = new DOMParser().parseFromString(outExisting, 'text/html');
    expect(parsedExisting.querySelector('.fullfold-tag-pills')).toBeNull();
    expect(parsedExisting.querySelector('.fullfold-keywords')).not.toBeNull();

    const withoutInline = `<!doctype html><html><body><p>正文没有话题</p></body></html>`;
    const outMissing = enhanceSnapshotHtml(withoutInline, markdown, { includeMeta: false });
    const parsedMissing = new DOMParser().parseFromString(outMissing, 'text/html');
    const pills = parsedMissing.querySelector('.fullfold-tag-pills');
    expect(pills?.textContent).toContain('#rust');
    expect(pills?.textContent).toContain('#pkm');
  });

  it('大小写不敏感定位 body 结尾，Unicode 字符不导致切位偏移', () => {
    const markdown = '正文\n\n## 来源信息\n\n**关键词：** GRC';
    const html = '<!doctype html><html><body><p>İstanbul 正文</p></BODY></html>';
    const out = enhanceSnapshotHtml(html, markdown, { includeMeta: false });
    const sectionAt = out.indexOf('<section class="fullfold-source-info"');
    const closeAt = out.indexOf('</BODY>');
    expect(sectionAt).toBeGreaterThan(-1);
    expect(closeAt).toBeGreaterThan(sectionAt);
    expect(out.slice(closeAt + '</BODY>'.length)).toBe('</html>');
    expect(out).not.toContain('<script');
    expect(out).not.toContain('onerror=');
  });
});
