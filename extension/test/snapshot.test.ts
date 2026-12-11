// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest';
import { buildSnapshotDocument } from '../src/lib/snapshot';
import { extractArticleFromHtml } from '../src/lib/article';

const PAGE = `<!doctype html>
<html lang="zh"><head>
<meta charset="utf-8">
<title>快照测试</title>
<meta http-equiv="refresh" content="0;url=https://tracker.example/">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  body { margin: 0; background: #fdf6ee; font-family: "Noto Serif SC", serif; }
  .hero > p { color: #F25C3B; line-height: 1.8; }
  .hero { padding: 24px; }
</style>
<script>window.__track = 1;</script>
</head>
<body class="post">
  <div id="webclipper-inpage-btn" class="webclipper-inpage-btn" style="position: fixed !important; z-index: 2147483647 !important;">
    <img src="https://track.example.com/overlay.png" alt="注入浮层图">保存
  </div>
  <div class="hero" style="border:1px solid #eee">
    <p onclick="steal()">正文第一段 <a href="javascript:alert(1)">点我</a></p>
    <img id="photo" src="https://cdn.example.com/a.jpg" srcset="https://cdn.example.com/a@2x.jpg 2x" width="800" height="600">
    <img id="pixel" src="https://track.example.com/p.gif" width="1" height="1">
  </div>
  <iframe src="https://ads.example.com/slot"></iframe>
  <script src="https://cdn.example.com/app.js"></script>
</body></html>`;

function loadPage(): Document {
  document.open();
  document.write(PAGE);
  document.close();
  return document;
}

describe('高保真离线快照', () => {
  afterEach(() => {
    document.head.innerHTML = '';
    document.body.innerHTML = '';
  });

  it('保留文档结构、样式表与类名', () => {
    const doc = loadPage();
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html.startsWith('<!doctype html>')).toBe(true);
    expect(snapshot.html).toContain('<head>');
    expect(snapshot.html).toContain('<title>快照测试</title>');
    expect(snapshot.html).toContain('data-fullfold-snapshot');
    expect(snapshot.html).toMatch(/background:\s*(#fdf6ee|rgb\(253, 246, 238\))/);
    expect(snapshot.html).toContain('.hero > p');
    expect(snapshot.html).toContain('class="post"');
    expect(snapshot.html).toContain('class="hero"');
    expect(snapshot.html).toContain('style="border:1px solid #eee"');
    expect(snapshot.html).toContain('<meta charset="utf-8">');
  });

  it('剔除脚本、事件属性、追踪像素与嵌入节点', () => {
    const doc = loadPage();
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).not.toContain('<script');
    expect(snapshot.html).not.toContain('__track');
    expect(snapshot.html).not.toContain('onclick');
    expect(snapshot.html).not.toContain('javascript:');
    expect(snapshot.html).not.toContain('<iframe');
    expect(snapshot.html).not.toContain('http-equiv');
    expect(snapshot.html).not.toContain('pixel');
    expect(snapshot.html).not.toContain('webclipper');
  });

  it('先配对所有图片再删除注入浮层，正文图不会错位', () => {
    const doc = loadPage();
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/a.jpg"');
    expect(snapshot.html).not.toContain('overlay.png');
    expect(snapshot.images).toEqual(['https://cdn.example.com/a.jpg']);
  });

  it('拦截实体/控制符混淆的危险协议与行内表达式', () => {
    const doc = loadPage();
    const link = doc.createElement('a');
    link.setAttribute('href', '&#106;avascript:alert(1)');
    link.textContent = '链接';
    const styled = doc.createElement('div');
    styled.setAttribute('style', 'width:expression(alert(1))');
    doc.body.append(link, styled);
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html.toLowerCase()).not.toContain('javascript:');
    expect(snapshot.html.toLowerCase()).not.toContain('expression(');
    expect(snapshot.html).toContain('链接');
  });

  it('浮层图与正文同 URL 时不会误删正文图', () => {
    document.open();
    document.write(`<html><body>
      <div id="webclipper-inpage-btn" style="position: fixed !important; z-index: 2147483647 !important;">
        <img src="https://cdn.example.com/a.jpg">
      </div>
      <article><img class="real" src="https://cdn.example.com/a.jpg"></article>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.images).toEqual(['https://cdn.example.com/a.jpg']);
    expect(snapshot.html).toContain('class="real"');
    expect(snapshot.html).not.toContain('webclipper');
  });

  it('超大数字实体不会抛 RangeError', () => {
    const doc = loadPage();
    const link = doc.createElement('a');
    link.setAttribute('href', '&#99999999999999999999;avascript:alert(1)');
    link.textContent = '超大实体';
    doc.body.appendChild(link);
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).toContain('超大实体');
    expect(snapshot.html.toLowerCase()).not.toContain('javascript:');
  });

  it('收集 CSS background-image 与 video poster，并排除定格遮罩', () => {
    document.open();
    document.write(`<html><head><base href="https://example.com/post"><style>.bg{background-image:url('/css-bg.jpg')}</style></head><body>
      <div class="bg" style="width:400px;height:300px"></div>
      <div style="background-image:url('/inline-bg.jpg');width:400px;height:300px"></div>
      <div style="background-image:url('/tracking.gif');width:1px;height:1px"></div>
      <video poster="/poster.jpg" style="width:400px;height:300px"></video>
      <div data-fullfold-snapshot-overlay="1"><img src="data:image/png;base64,AAAA"></div>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.images).toContain('https://example.com/css-bg.jpg');
    expect(snapshot.images).toContain('https://example.com/inline-bg.jpg');
    expect(snapshot.images).toContain('https://example.com/poster.jpg');
    expect(snapshot.images).not.toContain('https://example.com/tracking.gif');
    expect(snapshot.html).toContain('https://example.com/inline-bg.jpg');
    expect(snapshot.html).toContain('poster="https://example.com/poster.jpg"');
    expect(snapshot.html).not.toContain('data-fullfold-snapshot-overlay');
    expect(snapshot.images).not.toContain('data:image/png;base64,AAAA');
  });

  it('背景图/poster 的 HTML 与 image 清单使用同一升级后 URL', () => {
    document.open();
    document.write(`<html><head><base href="https://example.com/post"><style>
      .wechat{background-image:url('https://mmbiz.qpic.cn/mmbiz_jpg/a?wx_fmt=jpeg&tp=webp')}
      .bili{background-image:url('https://i0.hdslb.com/bfs/archive/a.jpg@100w_100h.webp')}
      .unsplash{background-image:url('https://images.unsplash.com/photo-1?w=400&q=80&ixid=abc')}
    </style></head><body>
      <div class="wechat" style="width:400px;height:300px"></div>
      <div class="bili" style="width:400px;height:300px"></div>
      <div class="unsplash" style="width:400px;height:300px"></div>
      <video poster="https://mmbiz.qpic.cn/mmbiz_jpg/poster?wx_fmt=jpeg&amp;tp=webp" style="width:400px;height:300px"></video>
      <div style="background-image:url('data:image/svg+xml;base64,AAAA'),url('https://cdn.example.com/after-data.png');width:400px;height:300px"></div>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    const wechat = 'https://mmbiz.qpic.cn/mmbiz_jpg/a?wx_fmt=jpeg';
    const bili = 'https://i0.hdslb.com/bfs/archive/a.jpg';
    const unsplash = 'https://images.unsplash.com/photo-1?ixid=abc&q=95';
    const poster = 'https://mmbiz.qpic.cn/mmbiz_jpg/poster?wx_fmt=jpeg';
    expect(snapshot.images).toEqual(expect.arrayContaining([wechat, bili, unsplash, poster, 'https://cdn.example.com/after-data.png']));
    expect(snapshot.html).toContain(`url("${wechat}")`);
    expect(snapshot.html).toContain(`url("${bili}")`);
    expect(snapshot.html).toContain(`url("${unsplash}")`);
    expect(snapshot.html).toContain(`poster="${poster}"`);
    expect(snapshot.html).not.toContain('tp=webp');
    expect(snapshot.html).not.toContain('@100w_100h');
    expect(snapshot.images).not.toContain('data:image/svg+xml;base64,AAAA');
  });

  it('定格遮罩里的截图图不会打乱正文图片配对', () => {
    document.open();
    document.write(`<html><body>
      <div data-fullfold-snapshot-overlay="1"><img src="data:image/png;base64,AAAA"></div>
      <article><img class="real" src="https://cdn.example.com/body.jpg"></article>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.images).toEqual(['https://cdn.example.com/body.jpg']);
    expect(snapshot.html).toContain('class="real"');
    expect(snapshot.html).toContain('src="https://cdn.example.com/body.jpg"');
    expect(snapshot.html).not.toContain('data-fullfold-snapshot-overlay');
  });

  it('把图片改成绝对地址并去掉 srcset', () => {
    const doc = loadPage();
    const snapshot = buildSnapshotDocument(doc, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/a.jpg"');
    expect(snapshot.html).not.toContain('srcset');
    expect(snapshot.html).not.toContain('a@2x.jpg');
    expect(snapshot.images).toEqual(['https://cdn.example.com/a.jpg']);
  });

  it('懒加载图只有 srcset 没有真实 src 时，从最大候选还原并进入下载清单', () => {
    document.open();
    document.write(`<html><body>
      <img class="lazy-photo" src="data:image/svg+xml;base64,AAAA"
        srcset="https://cdn.example.com/lazy-400.jpg 400w, https://cdn.example.com/lazy-800.jpg 800w"
        alt="懒加载图">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/lazy-800.jpg"');
    expect(snapshot.html).not.toContain('srcset');
    expect(snapshot.images).toEqual(['https://cdn.example.com/lazy-800.jpg']);
  });

  it('picture>source 的 srcset 在 img 无地址时也能还原并保持清单一致', () => {
    document.open();
    document.write(`<html><body>
      <picture>
        <source srcset="https://cdn.example.com/pic-640.webp 640w" type="image/webp">
        <source srcset="https://cdn.example.com/pic-1280.jpg 1280w">
        <img class="picture-photo" alt="响应式配图">
      </picture>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/pic-1280.jpg"');
    expect(snapshot.html).not.toContain('<source');
    expect(snapshot.html).not.toContain('srcset');
    expect(snapshot.images).toEqual(['https://cdn.example.com/pic-1280.jpg']);
  });

  it('noscript 文本形态里的回退图：占位 img 换真图并进入下载清单', () => {
    document.open();
    // 浏览器启用脚本时 noscript 内容是文本节点（标签以实体形式存在）。
    document.write(`<html><body>
      <article>
        <img class="lazy-fallback" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" alt="懒加载图">
        <noscript>&lt;img src="https://cdn.example.com/noscript-real.jpg"&gt;</noscript>
      </article>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/noscript-real.jpg"');
    expect(snapshot.html).not.toContain('data:image/gif');
    expect(snapshot.images).toEqual(['https://cdn.example.com/noscript-real.jpg']);
  });

  it('只在 noscript 里出现的图也补进下载清单（正文图照常优先）', () => {
    document.open();
    document.write(`<html><body>
      <article>
        <img src="https://cdn.example.com/visible.jpg">
        <noscript>&lt;img src="https://cdn.example.com/noscript-hi-res.jpg"&gt;</noscript>
      </article>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    // 正文已能显示的图不被 noscript 覆盖，但高清回退版本也一并入库。
    expect(snapshot.html).toContain('src="https://cdn.example.com/visible.jpg"');
    expect(snapshot.images).toContain('https://cdn.example.com/visible.jpg');
    expect(snapshot.images).toContain('https://cdn.example.com/noscript-hi-res.jpg');
  });

  it('noscript 回退里的统计像素不进快照下载清单', () => {
    document.open();
    document.write(`<html><body>
      <article>
        <img src="https://cdn.example.com/body.jpg">
        <noscript>&lt;img height="1" width="1" src="https://www.facebook.com/tr?id=1"&gt;</noscript>
        <noscript>&lt;img src="https://cdn.example.com/beacon.gif"&gt;</noscript>
        <noscript>&lt;img src="https://cdn.example.com/pixels-camera.jpg"&gt;</noscript>
      </article>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    // 正常回退图保留；1×1 统计像素与 beacon 一律剔除。
    expect(snapshot.images).toEqual([
      'https://cdn.example.com/body.jpg',
      'https://cdn.example.com/pixels-camera.jpg',
    ]);
  });

  it('srcset 候选仍优先于 noscript 回退，不回退既有优先级', () => {
    document.open();
    document.write(`<html><body>
      <img class="priority" src="data:image/svg+xml;base64,AAAA"
        srcset="https://cdn.example.com/best-1200.jpg 1200w">
      <noscript>&lt;img src="https://cdn.example.com/noscript-lower.jpg"&gt;</noscript>
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/best-1200.jpg"');
    expect(snapshot.images).toContain('https://cdn.example.com/best-1200.jpg');
  });

  it('srcset 使用相对地址时仍选取最大候选', () => {
    document.open();
    document.write(`<html><head><base href="https://example.com/post"></head><body>
      <img class="relative-photo" src="data:image/svg+xml;base64,AAAA"
        srcset="photo-400.jpg 400w, photo-800.jpg 800w" alt="相对候选">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://example.com/photo-800.jpg"');
    expect(snapshot.images).toEqual(['https://example.com/photo-800.jpg']);
  });

  it('srcset URL 查询串里的逗号不会被拆成新候选', () => {
    document.open();
    document.write(`<html><head><base href="https://example.com/post"></head><body>
      <img class="comma-photo" src="data:image/svg+xml;base64,AAAA"
        srcset="https://cdn.example.com/photo.jpg?resize=300,200 300w, https://cdn.example.com/photo.jpg?resize=800,600 800w"
        alt="查询串含逗号">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/photo.jpg?resize=800,600"');
    expect(snapshot.images).toEqual(['https://cdn.example.com/photo.jpg?resize=800,600']);
  });

  it('data:image/png 占位在有真实 srcset 时让位给真实候选', () => {
    document.open();
    document.write(`<html><body>
      <img class="png-placeholder" src="data:image/png;base64,iVBORw0KGgo="
        srcset="https://cdn.example.com/real-640.jpg 640w, https://cdn.example.com/real-1280.jpg 1280w"
        alt="PNG 占位">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/real-1280.jpg"');
    expect(snapshot.images).toEqual(['https://cdn.example.com/real-1280.jpg']);
  });

  it('没有 srcset 的纯内联 data:image/png 原样保留', () => {
    document.open();
    document.write(`<html><body>
      <img class="inline-png" src="data:image/png;base64,iVBORw0KGgo=" alt="内联图">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="data:image/png;base64,iVBORw0KGgo="');
    expect(snapshot.images).toEqual([]);
  });

  it('srcset 里的 data: 候选被跳过，后续真实候选仍能解析', () => {
    document.open();
    document.write(`<html><body>
      <img class="mixed-candidates" alt="混合候选"
        srcset="data:image/png;base64,AAAA 1x, https://cdn.example.com/after-data.jpg 2x">
    </body></html>`);
    document.close();
    const snapshot = buildSnapshotDocument(document, 'https://example.com/post');
    expect(snapshot.html).toContain('src="https://cdn.example.com/after-data.jpg"');
    expect(snapshot.images).toEqual(['https://cdn.example.com/after-data.jpg']);
  });
});

describe('正文剪藏附带快照', () => {
  it('提取结果带上整页快照并把快照图片并入下载清单', async () => {
    const body = Array.from({ length: 12 })
      .map((_, i) => `<p>第 ${i + 1} 段：这是用于验证正文提取长度的示例文字，内容足够长以便提取器判定为文章主体。</p>`)
      .join('');
    const page = `<!doctype html><html><head><title>带快照的文章</title>
      <style>body{background:#fafafa} article{max-width:720px;margin:0 auto}</style></head>
      <body><article><h1>带快照的文章</h1>${body}
      <img src="https://cdn.example.com/body.jpg" alt="配图"></article></body></html>`;
    const result = await extractArticleFromHtml('https://example.com/p/snap', '带快照的文章', page);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.snapshotHtml).toBeTruthy();
    expect(result.article.snapshotHtml).toContain('<html');
    expect(result.article.snapshotHtml).toContain('带快照的文章');
    expect(result.article.inlineImages).toContain('https://cdn.example.com/body.jpg');
  });
});
