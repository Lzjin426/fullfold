/**
 * 快照布局真浏览器对照用例（自包含、无外网；所有资源由 snapshot-layout.mjs 本地服务器提供）。
 *
 * 每个用例都给出原网页 HTML 与主容器选择器；脚本会用当前快照构建器生成快照，
 * 再在同一个 headless Chromium 视口里分别加载原页与快照，比较 body 宽度、
 * 主容器宽度/居中偏移，并验证 print 样式没有泄漏到屏幕态。
 */

const PIXEL = '/assets/layout-pixel.png';

function page(title, head, body, htmlAttrs = 'lang="zh-CN"') {
  return `<!doctype html>
<html ${htmlAttrs}><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
${head}
</head><body>${body}</body></html>`;
}

export const PRINT_SCREEN_COLOR = 'rgb(16, 185, 129)';
export const PRINT_ONLY_COLOR = 'rgb(220, 38, 38)';

function buildPrintStylesheetHtml() {
  return page(
    '布局对照：data.nlr.gov 打印样式隔离',
    `<style id="screen-style">
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; }
  body { font-family: "Noto Sans SC", "Microsoft YaHei", sans-serif; color: #1f2328; background: #f5f7fa; }
  .site-header { background: #ffffff; border-bottom: 1px solid #e6e8eb; }
  .page-shell { max-width: 1200px; margin: 0 auto; padding: 14px 24px; }
  .toolbar { background: #eef4ff; color: #1d4ed8; padding: 8px 24px; font-size: 13px; }
  .layout { display: flex; gap: 24px; max-width: 1200px; margin: 0 auto; padding: 24px; align-items: flex-start; }
  .main { flex: 1 1 auto; min-width: 0; max-width: 860px; margin: 0 auto; padding: 32px; background: #ffffff; border-radius: 8px; }
  .side { flex: 0 0 260px; width: 260px; padding: 16px; background: #ffffff; border-radius: 8px; }
  h1 { font-size: 28px; line-height: 1.35; margin: 0 0 16px; }
  .data-table { width: 100%; border-collapse: collapse; margin: 16px 0; }
  .data-table th, .data-table td { border: 1px solid #d0d5dd; padding: 8px 10px; text-align: left; }
  .print-scope-marker { background-color: ${PRINT_SCREEN_COLOR}; color: #ffffff; padding: 8px 12px; display: inline-block; }
  .article-image { display: block; max-width: 100%; height: auto; margin: 16px 0; }
  .site-footer { padding: 24px; text-align: center; color: #667085; }
  @media print {
    .main { max-width: 520px; }
    .print-scope-marker { color: ${PRINT_ONLY_COLOR}; }
  }
</style>
<style id="print-style" media="print">
  /* 仅打印生效；快照必须保持 @media print 包裹，屏幕态不得压窄版面。 */
  body { width: 680px; margin: 0; background: #ffffff; }
  .site-header, .site-footer, .side, .toolbar { display: none; }
  .layout { display: block; max-width: none; padding: 0; }
  .main { max-width: 480px; margin: 0; padding: 0; border-radius: 0; }
  .print-scope-marker { background-color: ${PRINT_ONLY_COLOR}; }
</style>`,
    `<header class="site-header"><div class="page-shell"><nav>首页 · 数据集 · 数据提交</nav></div></header>
<div class="toolbar">分享 · 打印 · 下载</div>
<div class="layout">
  <main class="main" id="main-content">
    <article>
      <h1>2026 年城市空气质量年度统计</h1>
      <p class="print-scope-marker">屏幕态颜色标记：原页与快照屏幕态都应保持绿色。</p>
      <p>摘要：本页用于真浏览器同视口对比原网页与离线快照的 body 宽度、主容器宽度与居中偏移。</p>
      <table class="data-table">
        <caption>示例城市空气质量统计</caption>
        <tbody>
          <tr><th>城市</th><th>PM2.5</th><th>PM10</th><th>AQI</th></tr>
          <tr><td>示例市甲</td><td>32</td><td>58</td><td>45</td></tr>
          <tr><td>示例市乙</td><td>41</td><td>67</td><td>56</td></tr>
          <tr><td>示例市丙</td><td>28</td><td>49</td><td>39</td></tr>
        </tbody>
      </table>
      <img class="article-image" src="${PIXEL}" width="720" height="320" alt="统计图">
      <p>结尾段落：打印样式绝不能把屏幕态主栏压窄或把 body 固定成打印宽度。</p>
    </article>
  </main>
  <aside class="side">
    <h2>数据集信息</h2>
    <p>下载次数：128</p>
    <p>更新日期：2026-12-01</p>
    <img src="${PIXEL}" width="200" height="100" alt="侧栏示意图">
  </aside>
</div>
<footer class="site-footer">国家数据开放平台示例页脚</footer>`,
  );
}

function buildLongTableCarouselHtml() {
  const rows = Array.from({ length: 30 }, (_, index) => {
    const n = String(index + 1).padStart(2, '0');
    return `<tr><td>R${n}</td><td>示例城市${index + 1}</td><td>${100 + index}</td><td>第 ${index + 1} 行示例数据</td></tr>`;
  }).join('\n');
  const slides = Array.from(
    { length: 5 },
    (_, index) =>
      `<figure class="carousel-slide"><img src="${PIXEL}" width="720" height="300" alt="轮播图 ${index + 1}"><figcaption>图 ${index + 1}：轮播示例</figcaption></figure>`,
  ).join('\n');
  const thumbs = Array.from(
    { length: 5 },
    (_, index) => `<img src="${PIXEL}" width="96" height="48" alt="缩略图 ${index + 1}">`,
  ).join('\n');
  return page(
    '布局对照：长表格与多图轮播',
    `<style>
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; }
  body { font-family: "Noto Sans SC", "Microsoft YaHei", sans-serif; color: #1f2328; background: #f5f7fa; }
  .site-header { background: #ffffff; border-bottom: 1px solid #e6e8eb; }
  .page-shell { max-width: 1200px; margin: 0 auto; padding: 14px 24px; }
  .report-layout { display: flex; gap: 24px; max-width: 1200px; margin: 0 auto; padding: 24px; align-items: flex-start; }
  .report-main { flex: 1 1 auto; min-width: 0; max-width: 860px; margin: 0 auto; padding: 32px; background: #ffffff; border-radius: 8px; }
  .report-aside { flex: 0 0 240px; width: 240px; padding: 16px; background: #ffffff; border-radius: 8px; }
  .carousel-track { display: flex; overflow: hidden; }
  .carousel-slide { flex: 0 0 100%; margin: 0; }
  .carousel-slide img { display: block; max-width: 100%; height: auto; }
  .carousel-thumbnails { display: flex; gap: 8px; margin-top: 12px; }
  .data-table { width: 100%; border-collapse: collapse; margin: 16px 0; font-size: 14px; }
  .data-table th, .data-table td { border: 1px solid #d0d5dd; padding: 6px 8px; text-align: left; }
  .site-footer { padding: 24px; text-align: center; color: #667085; }
</style>`,
    `<header class="site-header"><div class="page-shell"><nav>首页 · 数据提交</nav></div></header>
<div class="report-layout">
  <main class="report-main" id="main-content">
    <article>
      <h1>2026 年示例数据报告：长表格与多图轮播</h1>
      <p>摘要：本页包含 5 张轮播图与 30 行表格，用于核验布局与图片顺序。</p>
      <div class="carousel">
        <div class="carousel-track">${slides}</div>
        <div class="carousel-thumbnails">${thumbs}</div>
      </div>
      <h2>明细表格</h2>
      <table class="data-table">
        <thead><tr><th>编号</th><th>城市</th><th>数值</th><th>备注</th></tr></thead>
        <tbody>${rows}</tbody>
      </table>
      <p>表格结束标记：第 30 行之后仍保留这一句。</p>
    </article>
  </main>
  <aside class="report-aside">
    <h2>下载统计</h2>
    <p>浏览量：1024</p>
    <p>下载量：128</p>
  </aside>
</div>
<footer class="site-footer">示例页脚</footer>`,
  );
}

function buildTranslatedHtml() {
  return page(
    '布局对照：Chrome 网页翻译后',
    `<style>
  * { box-sizing: border-box; }
  html, body { margin: 0; padding: 0; }
  body { font-family: "Noto Sans SC", "Microsoft YaHei", sans-serif; color: #1f2328; background: #f5f7fa; }
  .site-header { background: #ffffff; border-bottom: 1px solid #e6e8eb; }
  .page-shell { max-width: 1120px; margin: 0 auto; padding: 14px 24px; }
  .article-page { display: flex; gap: 24px; max-width: 1120px; margin: 0 auto; padding: 24px; align-items: flex-start; }
  .article-main { flex: 1 1 auto; min-width: 0; max-width: 760px; margin: 0 auto; padding: 32px; background: #ffffff; border-radius: 8px; }
  .article-aside { flex: 0 0 220px; width: 220px; padding: 16px; background: #ffffff; border-radius: 8px; }
  .translated-flex { display: flex; flex-wrap: wrap; }
  .article-image { display: block; max-width: 100%; height: auto; margin: 16px 0; }
  pre { background: #f6f8fa; padding: 16px; border-radius: 8px; overflow: auto; }
  .site-footer { padding: 24px; text-align: center; color: #667085; }
</style>`,
    `<header class="site-header"><div class="page-shell"><nav>首页 · 文章</nav></div></header>
<div class="article-page">
  <main class="article-main" id="main-content">
    <article>
      <h1><font><font>示例译文：浏览器翻译后的文章标题</font></font></h1>
      <p><font><font>第一句译文，保留完整语义与布局。</font></font></p>
      <div class="translated-flex"><font>弹性布局中的第一句。</font><br><font>弹性布局中的第二句。</font></div>
      <p><font>第二段译文，用于核验主容器宽度与居中偏移。</font></p>
      <pre><code><font>def layout(width):\n    return max(width, 320)</font></code></pre>
      <img class="article-image" src="${PIXEL}" width="680" height="300" alt="译文配图">
      <p>结尾段落：翻译插入的 font 与 br 不应改变页面布局度量。</p>
    </article>
  </main>
  <aside class="article-aside">
    <h2>侧栏</h2>
    <p>作者：alice</p>
    <p>日期：2026-12-01</p>
  </aside>
</div>
<footer class="site-footer">示例页脚</footer>`,
    'lang="zh-CN" class="translated-ltr"',
  );
}

export const LAYOUT_CASES = [
  {
    id: 'print-stylesheet',
    title: 'print 样式隔离（data.nlr.gov 复现）',
    path: '/layout/print-stylesheet/original',
    mainSelector: '.main',
    markerSelector: '.print-scope-marker',
    expectedScreenMarkerColor: PRINT_SCREEN_COLOR,
    printOnlyMarkerColor: PRINT_ONLY_COLOR,
    printWidthSignature: 680,
    printMainWidthSignature: 480,
    tolerancePx: 2,
    buildHtml: buildPrintStylesheetHtml,
  },
  {
    id: 'long-table-carousel',
    title: '长表格与多图轮播',
    path: '/layout/long-table-carousel/original',
    mainSelector: '.report-main',
    tolerancePx: 2,
    buildHtml: buildLongTableCarouselHtml,
  },
  {
    id: 'chrome-translate',
    title: 'Chrome 网页翻译后 DOM',
    path: '/layout/chrome-translate/original',
    mainSelector: '.article-main',
    tolerancePx: 2,
    buildHtml: buildTranslatedHtml,
  },
];
