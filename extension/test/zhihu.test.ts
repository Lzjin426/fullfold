// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  applyZhihuFormulaTokens,
  cleanZhihuDocTitle,
  hasPendingZhihuMath,
  isZhihuFormulaRendered,
  isZhihuJunkImage,
  hydrateZhihuImages,
  isZhihuDisplayFormula,
  isZhihuFormulaImage,
  parseZhihuContent,
  renderPendingZhihuFormulasAsImages,
  replaceZhihuFormulasWithTokens,
  upgradeZhihuImageUrl,
  zhihuFormulaLatex,
  zhihuPageKind,
  zhihuSiteAdapter,
} from '../src/lib/sites/zhihu';

const ANSWER_URL = 'https://www.zhihu.com/question/123456789/answer/987654321';
const QUESTION_URL = 'https://www.zhihu.com/question/123456789';
const COLUMN_URL = 'https://zhuanlan.zhihu.com/p/654321';

/** 懒加载 svg 占位 + data-original 真实原图 + 公式 + 头像/图标 + 评论区，模拟真实回答体。 */
function questionFixture(): string {
  return `
    <h1 class="QuestionHeader-title">如何评价示例产品？</h1>
    <div class="QuestionRichText"><div class="RichText">
      <p>问题描述正文，足够长以便提取器识别。</p>
    </div></div>
    <div class="Question-sideColumn"><img src="https://pic1.zhimg.com/v2-side_s.jpg"></div>
    <div class="List-item AnswerItem" itemid="987654321">
      <div class="AuthorInfo">
        <img class="Avatar" src="https://pic1.zhimg.com/v2-8a1b2c3d4e5f60718293a4b5c6d7e8f9_xl.jpg">
        <span class="AuthorInfo-name">回答者甲</span>
      </div>
      <div class="ContentItem-time">发布于 2024-05-01 12:00</div>
      <div class="RichText ztext">
        <p>这是第一个回答的正文内容，足够长以便正文提取稳定进入主栏。</p>
        <img src="data:image/svg+xml;utf8,&lt;svg xmlns=&quot;http://www.w3.org/2000/svg&quot;&gt;&lt;/svg&gt;"
          data-original="//pic1.zhimg.com/v2-contentabc123_720w.jpg"
          data-actualsrc="//pic1.zhimg.com/v2-contentabc123_720w.jpg" alt="配图">
        <img class="eeimg" eeimg="1" src="https://www.zhihu.com/equation?tex=E%3Dmc%5E2" alt="E=mc^2" width="120" height="20">
        <img width="16" height="16" src="https://static.zhihu.com/icon-help.png" alt="">
        <img src="https://pic1.zhimg.com/v2-deadbeefdeadbeef_s.jpg" alt="小头像">
      </div>
      <div class="ContentItem-actions">赞同 1.2 万 · 评论 300</div>
    </div>
    <div class="List-item AnswerItem" itemid="111111111">
      <div class="AuthorInfo"><span class="AuthorInfo-name">回答者乙</span></div>
      <div class="ContentItem-time">发布于 2024-06-02 09:30</div>
      <div class="RichText ztext">
        <p>这是第二个回答的正文内容，用于验证问题页多回答拼接。</p>
        <img data-original="https://pic2.zhimg.com/v2-second_1440w.jpg" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">
      </div>
    </div>
    <div class="Comments-container">
      <div class="Comment"><img src="https://pic3.zhimg.com/v2-comment.jpg">评论区不应读取</div>
    </div>`;
}

describe('知乎适配', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '<title>如何评价示例产品？ - 知乎</title>';
  });

  it('按 URL 只接管问题/回答/专栏页，其它知乎页面回退通用路径', () => {
    expect(zhihuPageKind(QUESTION_URL)).toBe('question');
    expect(zhihuPageKind(ANSWER_URL)).toBe('answer');
    expect(zhihuPageKind(COLUMN_URL)).toBe('column');
    expect(zhihuPageKind('https://www.zhihu.com/people/someone')).toBeNull();
    expect(zhihuPageKind('https://www.zhihu.com/search?q=x')).toBeNull();
    expect(zhihuPageKind('https://zhuanlan.zhihu.com/')).toBeNull();
    expect(findAdapter(QUESTION_URL)?.id).toBe('zhihu');
    expect(findAdapter(COLUMN_URL)?.id).toBe('zhihu');
    expect(findAdapter('https://www.zhihu.com/people/someone')).toBeNull();
    expect(findAdapter('https://evil-zhihu.com/question/1')).toBeNull();
  });

  it('图床升级到 _r 原图，公式地址原样保留', () => {
    expect(upgradeZhihuImageUrl('//pic1.zhimg.com/v2-abc_720w.jpg')).toBe(
      'https://pic1.zhimg.com/v2-abc_r.jpg',
    );
    expect(upgradeZhihuImageUrl('https://pic2.zhimg.com/v2-abc_b.png')).toBe(
      'https://pic2.zhimg.com/v2-abc_r.png',
    );
    expect(upgradeZhihuImageUrl('https://www.zhihu.com/equation?tex=E%3Dmc%5E2')).toBe(
      'https://www.zhihu.com/equation?tex=E%3Dmc%5E2',
    );
    expect(upgradeZhihuImageUrl('https://cdn.example.com/a.jpg')).toBe('https://cdn.example.com/a.jpg');
  });

  it('问题页：懒加载图取 data-original 原图、旧式公式图转定界 LaTeX、头像/图标与评论区排除', async () => {
    document.body.innerHTML = questionFixture();
    const result = await zhihuSiteAdapter.extractArticle(document, window, QUESTION_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const article = result.article;
    expect(article.title).toBe('如何评价示例产品？');
    // 两张正文图都升级到 _r 原图（_720w / _1440w 被替换）
    expect(article.markdown).toContain('https://pic1.zhimg.com/v2-contentabc123_r.jpg');
    expect(article.markdown).toContain('https://pic2.zhimg.com/v2-second_r.jpg');
    expect(article.markdown).not.toContain('_720w');
    // 旧行为：data: 占位与空 src 会被当成图或漏掉；新行为必须拿到真实地址
    expect(article.markdown).not.toContain('data:image/svg');
    // 公式不再按图片输出：方程渲染图转成带定界的 LaTeX 文本
    expect(article.markdown).not.toContain('https://www.zhihu.com/equation?tex=');
    expect(article.markdown).toContain('$E=mc^2$');
    // 头像 / 图标 / 评论区 / 侧栏不进正文与清单
    expect(article.markdown).not.toContain('_xl.jpg');
    expect(article.markdown).not.toContain('v2-deadbeefdeadbeef_s.jpg');
    expect(article.markdown).not.toContain('icon-help');
    expect(article.markdown).not.toContain('评论区不应读取');
    expect(article.inlineImages).toEqual(
      expect.arrayContaining([
        'https://pic1.zhimg.com/v2-contentabc123_r.jpg',
        'https://www.zhihu.com/equation?tex=E%3Dmc%5E2',
      ]),
    );
    expect(article.inlineImages.some((url) => url.includes('_xl.jpg'))).toBe(false);
    // 快照离线可看：真实图地址写进快照，占位与噪音节点全部剔除
    expect(article.snapshotHtml).toContain('https://pic1.zhimg.com/v2-contentabc123_r.jpg');
    expect(article.snapshotHtml).toContain('https://www.zhihu.com/equation?tex=E%3Dmc%5E2');
    expect(article.snapshotHtml).not.toContain('data:image/svg');
    expect(article.snapshotHtml).not.toContain('ContentItem-actions');
  });

  it('回答页只取 URL 指向的那条回答，不串入其它回答', async () => {
    document.body.innerHTML = questionFixture();
    const content = parseZhihuContent(document, ANSWER_URL);
    expect(content?.answers).toHaveLength(1);
    expect(content?.answers[0]?.author).toBe('回答者甲');
    const result = await zhihuSiteAdapter.extractArticle(document, window, ANSWER_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('第一个回答的正文内容');
    expect(result.article.markdown).not.toContain('第二个回答的正文内容');
    expect(result.article.published_at).toBe('2024-05-01');
    expect(result.article.authorAvatarUrl).toBe(
      'https://pic1.zhimg.com/v2-8a1b2c3d4e5f60718293a4b5c6d7e8f9_xl.jpg',
    );
  });

  it('专栏页：正文图升级原图并生成可离线快照', async () => {
    document.body.innerHTML = `
      <h1 class="Post-Title">专栏文章标题</h1>
      <div class="Post-Author"><span class="AuthorInfo-name">专栏作者</span></div>
      <div class="ContentItem-time">编辑于 2024-07-08 10:00</div>
      <div class="Post-RichTextContainer"><div class="RichText">
        <p>专栏正文第一段，内容足够长以便提取器识别主栏。</p>
        <img src="data:image/svg+xml;base64,AAAA" data-original="https://pic4.zhimg.com/v2-columnimg_720w.jpg">
        <p>专栏正文第二段，继续补充足够篇幅。</p>
      </div></div>`;
    const result = await zhihuSiteAdapter.extractArticle(document, window, COLUMN_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('专栏文章标题');
    expect(result.article.author).toBe('专栏作者');
    expect(result.article.published_at).toBe('2024-07-08');
    expect(result.article.markdown).toContain('https://pic4.zhimg.com/v2-columnimg_r.jpg');
    expect(result.article.snapshotHtml).toContain('https://pic4.zhimg.com/v2-columnimg_r.jpg');
    // 站点级开关不进弹窗
    expect(findAdapter(COLUMN_URL)?.siteLabel).toBe('知乎');
  });

  it('精准收图：只回收正文图与公式，不带头像/图标', async () => {
    document.body.innerHTML = questionFixture();
    const collected = await zhihuSiteAdapter.collectImages?.(document, window, QUESTION_URL, {});
    const urls = (collected?.images ?? []).map((img) => img.url);
    expect(urls).toEqual([
      'https://pic1.zhimg.com/v2-contentabc123_r.jpg',
      'https://www.zhihu.com/equation?tex=E%3Dmc%5E2',
      'https://pic2.zhimg.com/v2-second_r.jpg',
    ]);
    expect(urls.some((url) => url.includes('_xl.jpg') || url.includes('icon'))).toBe(false);
    const probe = zhihuSiteAdapter.probe(document, QUESTION_URL);
    expect(probe?.badgeText).toContain('2 个回答');
    expect(probe?.imageCountHint).toBe(3);
  });

  it('公式判定优先于图标尺寸：小尺寸 eeimg 不会被当成小图标删掉', () => {
    document.body.innerHTML = `
      <img class="eeimg" src="https://www.zhihu.com/equation?tex=x" width="18" height="18">
      <img src="https://static.zhihu.com/icon-small.png" width="18" height="18">`;
    const [formula, icon] = Array.from(document.querySelectorAll('img'));
    expect(isZhihuFormulaImage(formula!)).toBe(true);
    expect(isZhihuFormulaImage(icon!)).toBe(false);
  });
});

/**
 * 现网知乎公式节点（2026-12 实测）：`span.ztext-math[data-eeimg][data-tex]`，
 * MathJax 未渲染时 `math-holder` 显示明文 TeX；渲染后第二个 span 里
 * 出现 `.MathJax_Preview` + `.MathJax_SVG`，holder 由页面 CSS 隐藏。
 */
const RENDERED_DISPLAY_TEX =
  ' \\omega_R = \\alpha_R \\lVert i \\rVert^2 \\;\\ll\\; \\omega_\\gamma ';
const INLINE_TEX = '\\omega_\\gamma = 2\\gamma\\psi_f^2';

function newMarkupFixture(): string {
  return `
    <h1 class="Post-Title">磁链观测器增益整定</h1>
    <div class="Post-RichTextContainer"><div class="RichText">
      <p>前文说明文字，磁链观测器带宽须与 PLL 拉开量级。</p>
      <p>行内公式<span class="ztext-math" data-eeimg="1" data-tex="${INLINE_TEX}"><span></span><span><script type="math/tex;mode=inline">${INLINE_TEX}</script><span class="tex2jax_ignore math-holder">${INLINE_TEX}</span></span></span>混排在句子里。</p>
      <p><span class="ztext-math" data-eeimg="2" data-tex="${RENDERED_DISPLAY_TEX}"><span></span><span><span class="MathJax_Preview" style="color: inherit;"></span><span class="MathJax_SVG" data-mathml="&lt;math display=&quot;block&quot;&gt;&lt;mi&gt;omega&lt;/mi&gt;&lt;/math&gt;"><svg width="2ex" height="2ex"><g><path d="M0 0"/></g></svg></span><span class="tex2jax_ignore math-holder">${RENDERED_DISPLAY_TEX}</span></span></span></p>
      <p>后文继续说明。</p>
    </div></div>`;
}

describe('知乎公式定界（现网 span.ztext-math）', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '<title>磁链观测器增益整定 - 知乎</title>';
  });

  it('纯净阅读：行内 $…$、块级 $$…$$ 独占一行，不残留裸 TeX / MathJax / 占位符', async () => {
    document.body.innerHTML = newMarkupFixture();
    const result = await zhihuSiteAdapter.extractArticle(document, window, COLUMN_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;

    // 行内公式：带 $ 定界、下标下划线不被转义破坏
    expect(md).toContain(`$${INLINE_TEX}$`);
    expect(md).not.toContain('\\_');
    // 块级公式：独占一整行
    expect(
      md.split('\n').some((line) => line.trim() === `$$${RENDERED_DISPLAY_TEX.trim()}$$`),
    ).toBe(true);
    // 裸 TeX 不能以普通文本形式漏进正文，占位符不能残留
    expect(md).not.toContain('math-holder');
    expect(md).not.toContain('MathJax');
    expect(md).not.toContain('FFMATH');
    // html 兜底同样回填定界，而不是占位符
    expect(result.article.html).toContain('$\\omega_\\gamma');
    expect(result.article.html).not.toContain('FFMATH');
    // 公式不作为正文图片下载：只保留快照兜底要用的 equation 渲染图（此处仅未渲染的行内公式一条）
    expect(result.article.markdown).not.toContain('https://www.zhihu.com/equation?tex=');
    expect(result.article.inlineImages).toEqual([
      `https://www.zhihu.com/equation?tex=${encodeURIComponent(INLINE_TEX)}`,
    ]);
  });

  it('网页快照：渲染好的公式保留 MathJax SVG，未渲染的改回 equation 渲染图进下载清单', async () => {
    document.body.innerHTML = newMarkupFixture();
    const result = await zhihuSiteAdapter.extractArticle(document, window, COLUMN_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const snap = result.article.snapshotHtml ?? '';
    // 已渲染的块级公式：SVG 原样进快照
    expect(snap).toContain('MathJax_SVG');
    expect(snap).toContain('ztext-math');
    // 未渲染的行内公式：改回 equation 渲染图，离线可下载显示
    const fallbackUrl = `https://www.zhihu.com/equation?tex=${encodeURIComponent(INLINE_TEX)}`;
    expect(snap).toContain(fallbackUrl.replace(/&/g, '&amp;'));
    expect(result.article.inlineImages).toContain(fallbackUrl);
    // 快照不做 LaTeX 文本转换
    expect(snap).not.toContain('FFMATH');
    expect(snap).not.toContain(`$${INLINE_TEX}$`);
  });

  it('renderPendingZhihuFormulasAsImages 只替换未渲染公式，渲染好的保持原样', () => {
    const holder = document.createElement('div');
    holder.innerHTML = newMarkupFixture();
    const converted = renderPendingZhihuFormulasAsImages(holder);
    expect(converted).toBe(1);
    const spans = Array.from(holder.querySelectorAll('span.ztext-math'));
    const pendingImg = spans[0]!.querySelector('img');
    expect(pendingImg?.getAttribute('src')).toBe(
      `https://www.zhihu.com/equation?tex=${encodeURIComponent(INLINE_TEX)}`,
    );
    // 明文 TeX 兜底节点被整体清掉，不会在离线快照里露出来
    expect(spans[0]!.textContent).toBe('');
    // 已渲染的块级公式不动
    expect(spans[1]!.querySelector('.MathJax_SVG')).not.toBeNull();
    expect(spans[1]!.querySelector('img')).toBeNull();
  });

  it('公式节点提取与模式判定：data-tex 优先、旧式 equation?tex= 解码、display 启发', () => {
    document.body.innerHTML = `
      <span class="ztext-math" data-eeimg="2" data-tex="a = b"><script type="math/tex;mode=inline">x</script></span>
      <span class="ztext-math"><script type="math/tex;mode=display">y</script></span>
      <img class="eeimg" src="https://www.zhihu.com/equation?tex=E%3Dmc%5E2+%5Comega">
      <img class="eeimg" src="https://www.zhihu.com/equation?tex=${encodeURIComponent('\\frac{a}{b} + '.repeat(8))}">`;
    const [spanDisplay, scriptDisplay, shortImg, longImg] = Array.from(
      document.querySelectorAll<HTMLElement>('span.ztext-math, img.eeimg'),
    );
    expect(zhihuFormulaLatex(spanDisplay!)).toBe('a = b');
    expect(isZhihuDisplayFormula(spanDisplay!, 'a = b')).toBe(true);
    expect(zhihuFormulaLatex(scriptDisplay!)).toBe('y');
    expect(isZhihuDisplayFormula(scriptDisplay!, 'y')).toBe(true);
    const imgTex = zhihuFormulaLatex(shortImg!);
    expect(imgTex).toBe('E=mc^2 \\omega');
    expect(isZhihuDisplayFormula(shortImg!, imgTex!)).toBe(false);
    const longTex = zhihuFormulaLatex(longImg!);
    expect(longTex!.startsWith('\\frac{a}{b}')).toBe(true);
    expect(isZhihuDisplayFormula(longImg!, longTex!)).toBe(true);
  });

  it('replaceZhihuFormulasWithTokens 文档顺序编号，回填后 token 清零', () => {
    const holder = document.createElement('div');
    holder.innerHTML = newMarkupFixture();
    const formulas = replaceZhihuFormulasWithTokens(holder);
    expect(formulas).toHaveLength(2);
    expect(formulas[0]!.display).toBe(false);
    expect(formulas[0]!.latex).toBe(INLINE_TEX);
    expect(formulas[1]!.display).toBe(true);
    expect(holder.textContent).not.toContain('math-holder');
    expect(holder.textContent).toContain(formulas[0]!.token);
    const back = applyZhihuFormulaTokens(
      `甲${formulas[0]!.token}乙\n\n${formulas[1]!.token}\n`,
      formulas,
      'markdown',
    );
    expect(back).toContain(`甲$${INLINE_TEX}$乙`);
    expect(back).toContain(`$$${RENDERED_DISPLAY_TEX.trim()}$$`);
    expect(back).not.toContain('FFMATH');
  });

  it('MathJax v3 的 <mjx-container> 视为已渲染，不再被改成 equation 渲染图', () => {
    const holder = document.createElement('div');
    holder.innerHTML =
      '<span class="ztext-math" data-tex="a+b"><mjx-container class="MathJax"><svg><g></g></svg></mjx-container></span>' +
      '<span class="ztext-math" data-tex="c+d"></span>';
    const [rendered, pending] = Array.from(holder.querySelectorAll('span.ztext-math'));
    expect(isZhihuFormulaRendered(rendered!)).toBe(true);
    expect(isZhihuFormulaRendered(pending!)).toBe(false);
    document.body.innerHTML = '<span class="ztext-math"><mjx-container><svg></svg></mjx-container></span>';
    expect(hasPendingZhihuMath(document)).toBe(false);
    const converted = renderPendingZhihuFormulasAsImages(holder);
    expect(converted).toBe(1);
    expect(rendered!.querySelector('mjx-container')).not.toBeNull();
    expect(rendered!.querySelector('img')).toBeNull();
  });

  it('头像地址带查询参数时仍按头像丢弃，不泄漏进正文与下载清单', () => {
    const holder = document.createElement('div');
    holder.innerHTML =
      '<p>' +
      '<img src="https://pic1.zhimg.com/v2-8a1b2c3d4e5f60718293a4b5c6d7e8f9_xl.jpg?x-oss-process=image%2Fresize%2Cw_200">' +
      '<img src="https://pic1.zhimg.com/v2-contentabc123_720w.jpg?source=172ae18b" data-original="https://pic1.zhimg.com/v2-contentabc123_720w.jpg?source=172ae18b">' +
      '</p>';
    const [avatar, bodyImg] = Array.from(holder.querySelectorAll('img'));
    expect(isZhihuJunkImage(avatar!)).toBe(true);
    expect(isZhihuJunkImage(bodyImg!)).toBe(false);
    const urls = hydrateZhihuImages(holder, 'https://zhuanlan.zhihu.com/p/1');
    expect(urls).toEqual(['https://pic1.zhimg.com/v2-contentabc123_r.jpg?source=172ae18b']);
    expect(holder.querySelectorAll('img')).toHaveLength(1);
  });

  it('hasPendingZhihuMath：未渲染公式才触发保存前扫页', () => {
    document.body.innerHTML = `
      <span class="ztext-math" data-tex="a"><span class="tex2jax_ignore math-holder">a</span></span>`;
    expect(hasPendingZhihuMath(document)).toBe(true);
    document.body.innerHTML = `
      <span class="ztext-math" data-tex="a"><span class="MathJax_SVG"><svg></svg></span><span class="tex2jax_ignore math-holder">a</span></span>`;
    expect(hasPendingZhihuMath(document)).toBe(false);
  });

  it('多回答页面：各块公式占位符跨块编号，互不覆盖', async () => {
    const answers = ['\\alpha_A + \\beta_A', '\\gamma_B + \\delta_B'];
    document.body.innerHTML = `
      <h1 class="QuestionHeader-title">多回答公式回归</h1>
      ${answers
        .map(
          (tex, i) => `
        <div class="List-item AnswerItem" itemid="${1000 + i}">
          <div class="AuthorInfo"><span class="AuthorInfo-name">回答者${i}</span></div>
          <div class="RichText ztext">
            <p>第 ${i} 个回答正文，公式 <span class="ztext-math" data-eeimg="1" data-tex="${tex}"><span></span><span><script type="math/tex;mode=inline">${tex}</script><span class="tex2jax_ignore math-holder">${tex}</span></span></span> 用于区分不同回答。</p>
          </div>
        </div>`,
        )
        .join('')}`;
    const result = await zhihuSiteAdapter.extractArticle(document, window, QUESTION_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    for (const tex of answers) expect(md).toContain(`$${tex}$`);
    // 旧实现每块从 0 编号：第二个回答的公式会被第一个回答的 LaTeX 覆盖。
    expect(md).not.toContain('FFMATH');
    const first = md.indexOf('\\alpha_A');
    const second = md.indexOf('\\gamma_B');
    expect(first).toBeGreaterThanOrEqual(0);
    expect(second).toBeGreaterThan(first);
  });
});

describe('知乎元数据清洗（真页回归）', () => {
  it('剥掉登录态通知前缀，优先结构化标题', async () => {
    expect(cleanZhihuDocTitle('(1 封私信 / 34 条消息) 示例标题 - 知乎')).toBe('示例标题');
    expect(cleanZhihuDocTitle('(3 条消息) 另一个标题 - 知乎')).toBe('另一个标题');

    document.head.innerHTML = `
      <title>(1 封私信 / 34 条消息) 新布局问题标题 - 知乎</title>
      <meta itemprop="name" content="新布局问题标题">`;
    document.body.innerHTML = `
      <div class="QuestionRichText"><div class="RichText"><p>问题描述。</p></div></div>
      <div class="List-item AnswerItem" itemid="42">
        <div class="AuthorInfo"><span class="AuthorInfo-name">alice​</span></div>
        <div class="ContentItem-time">发布于 2026-12-01 12:00</div>
        <div class="RichText ztext"><p>在新布局下，回答正文仍应正常提取。</p></div>
      </div>`;
    const result = await zhihuSiteAdapter.extractArticle(document, window, QUESTION_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.title).toBe('新布局问题标题');
    expect(result.article.markdown).not.toContain('封私信');
    expect(result.article.author).toBe('alice');
  });
});

describe('知乎回答身份绑定（审计 #16）', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    document.head.innerHTML = '<title>如何评价示例产品？ - 知乎</title>';
  });

  it('单回答 URL 下目标容器缺身份且存在其他回答时不猜、不串入他人正文', async () => {
    document.body.innerHTML = `
      <h1 class="QuestionHeader-title">如何评价示例产品？</h1>
      <div class="List-item AnswerItem">
        <div class="AuthorInfo"><span class="AuthorInfo-name">甲</span></div>
        <div class="RichText"><p>甲的回答正文</p></div>
      </div>
      <div class="List-item AnswerItem" itemid="111111111">
        <div class="AuthorInfo"><span class="AuthorInfo-name">乙</span></div>
        <div class="RichText"><p>乙的回答正文</p></div>
      </div>`;
    expect(parseZhihuContent(document, ANSWER_URL)?.answers ?? []).toHaveLength(0);
    const result = await zhihuSiteAdapter.extractArticle(document, window, ANSWER_URL, {});
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.error).toContain('没能确认目标回答的身份');
  });

  it('支持 answer_ 前缀身份并只取 URL 指向的唯一回答', async () => {
    document.body.innerHTML = `
      <h1 class="QuestionHeader-title">如何评价示例产品？</h1>
      <div class="List-item AnswerItem" itemid="answer_987654321">
        <div class="AuthorInfo"><span class="AuthorInfo-name">目标作者</span></div>
        <div class="RichText"><p>目标回答正文</p></div>
      </div>
      <div class="List-item AnswerItem" itemid="111111111">
        <div class="AuthorInfo"><span class="AuthorInfo-name">其他作者</span></div>
        <div class="RichText"><p>其他回答正文</p></div>
      </div>`;
    const result = await zhihuSiteAdapter.extractArticle(document, window, ANSWER_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.author).toBe('目标作者');
    expect(result.article.markdown).toContain('目标回答正文');
    expect(result.article.markdown).not.toContain('其他回答正文');
  });

  it('整页只有唯一未标身份的回答时仍可兼容兜底', async () => {
    document.body.innerHTML = `
      <h1 class="QuestionHeader-title">如何评价示例产品？</h1>
      <div class="List-item AnswerItem">
        <div class="AuthorInfo"><span class="AuthorInfo-name">唯一作者</span></div>
        <div class="RichText"><p>唯一回答正文</p></div>
      </div>`;
    const result = await zhihuSiteAdapter.extractArticle(document, window, ANSWER_URL, {});
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('唯一回答正文');
    expect(result.article.author).toBe('唯一作者');
  });
});
