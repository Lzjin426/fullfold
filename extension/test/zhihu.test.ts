// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { findAdapter } from '../src/lib/sites/registry';
import {
  isZhihuFormulaImage,
  parseZhihuContent,
  upgradeZhihuImageUrl,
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

  it('问题页：懒加载图取 data-original 原图、公式保留、头像/图标与评论区排除', async () => {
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
    // 公式按图片保留
    expect(article.markdown).toContain('https://www.zhihu.com/equation?tex=E%3Dmc%5E2');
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
