// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  extractClipTemplate,
  parseTableDom,
  validateTemplateLimits,
  type ProductTemplate,
  type SelectionTemplate,
  type TableTemplate,
} from '../src/lib/templates';
import { buildArticlePayload, buildExtractedArticlePayload } from '../src/lib/payload';
import { extractArticleFromHtml } from '../src/lib/article';

function parseDoc(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

const PRODUCT_HTML = `<!doctype html>
<html lang="zh-CN"><head>
  <meta charset="utf-8">
  <title>暮色 M2 蘑菇台灯 - 木屿家居</title>
  <meta property="og:type" content="product">
  <meta property="og:title" content="暮色 M2 蘑菇台灯">
  <meta property="og:site_name" content="木屿家居旗舰店">
  <meta property="product:price:amount" content="369">
  <meta property="product:price:currency" content="CNY">
  <script type="application/ld+json">
  {
    "@context": "https://schema.org",
    "@type": "Product",
    "name": "暮色 M2 蘑菇台灯",
    "brand": { "@type": "Brand", "name": "木屿" },
    "image": ["https://cdn.example.com/lamp-main.jpg", "https://cdn.example.com/lamp-side.jpg"],
    "offers": { "@type": "Offer", "price": "369", "priceCurrency": "CNY" },
    "additionalProperty": [{ "name": "商品编号", "value": "MY-M2-GN28" }]
  }
  </script>
</head><body>
  <header><nav><a href="/">首页</a></nav></header>
  <main>
    <article class="product-detail">
      <div class="product-gallery">
        <img src="/img/lamp-main.jpg" alt="蘑菇台灯正面">
        <img data-src="/img/lamp-detail.jpg" alt="蘑菇台灯细节">
      </div>
      <div class="product-info">
        <h1>暮色 M2 蘑菇台灯</h1>
        <p class="subtitle">雾松绿 · 经典款 · 直径 28 cm</p>
        <div class="product-price"><span>¥ 369</span></div>
        <form action="/cart/add" class="buy-form">
          <label for="variant-style">已选款式</label>
          <select id="variant-style" name="style">
            <option value="plug">插电款</option>
            <option value="usb">USB 款</option>
          </select>
          <fieldset>
            <legend>色温</legend>
            <label><input type="radio" name="cct" value="3000" checked>暖白光 3000 K</label>
            <label><input type="radio" name="cct" value="4000">自然光 4000 K</label>
          </fieldset>
          <label for="variant-size">尺寸</label>
          <select id="variant-size" name="size">
            <option value="28">直径 28 cm</option>
            <option value="35">直径 35 cm</option>
          </select>
          <label for="ship-country">配送国家</label>
          <select id="ship-country" name="country"><option>中国大陆</option></select>
          <button type="submit">加入购物车</button>
        </form>
        <dl>
          <dt>材质</dt><dd>铝制灯罩、钢制底座</dd>
          <dt>商品编号</dt><dd>MY-M2-GN28</dd>
        </dl>
        <details>
          <summary>查看原页优惠和价格条件</summary>
          <p>会员券后 ¥329，满 350 减 40 元会员券未确认领取，保留原标价 ¥369，其他尺寸起售价不计入本款。</p>
        </details>
      </div>
    </article>
  </main>
</body></html>`;

const PRODUCT_DOM_ONLY_HTML = `<!doctype html>
<html><head><title>A Light in the Attic</title></head><body>
  <article class="product_page">
    <div id="product_gallery"><img src="/media/book.jpg" alt="书封"></div>
    <div class="product_main">
      <h1>A Light in the Attic</h1>
      <p class="price_color">£51.77</p>
      <form action="/basket/add"><button type="submit">Add to basket</button></form>
      <table><tbody>
        <tr><th>UPC</th><td>a897fe39b1053632</td></tr>
        <tr><th>Product Type</th><td>Books</td></tr>
      </tbody></table>
    </div>
  </article>
</body></html>`;

const SELECTION_COLUMNS_HTML = `<!doctype html>
<html lang="zh-CN"><head>
  <meta charset="utf-8">
  <title>R 系列减速机参数对比</title>
  <meta property="og:site_name" content="北辰传动">
</head><body>
  <article>
    <header><h1>R 系列减速机参数对比</h1></header>
    <section>
      <p class="context">原页工况为输入转速 1,500 r/min，速比 25，连续运行。以下为厂家样本中的额定值。</p>
      <table>
        <thead>
          <tr><th>参数</th><th>R63</th><th>R80 <small>已收藏</small></th><th>R100</th></tr>
        </thead>
        <tbody>
          <tr><td>速比 i</td><td>25</td><td>25</td><td>25</td></tr>
          <tr><td>输出转速 (r/min)</td><td>60</td><td>60</td><td>60</td></tr>
          <tr><td>额定输出扭矩 (N·m)</td><td>315</td><td>560</td><td>900</td></tr>
          <tr><td>输出轴径 (mm)</td><td>35</td><td>45</td><td>55</td></tr>
          <tr><td>中心高 (mm)</td><td>112</td><td>140</td><td>160</td></tr>
          <tr><td>质量 (kg)</td><td>28</td><td>46</td><td></td></tr>
        </tbody>
      </table>
      <p class="source-note">扭矩、输出转速与速比来自选型表 4.2；输出轴径与中心高来自外形尺寸表 4.3；R100 质量原页未列，留空。</p>
    </section>
  </article>
</body></html>`;

const SELECTION_ROWS_HTML = `<!doctype html>
<html lang="zh-CN"><head>
  <meta charset="utf-8"><title>2026 款伺服电机参数对比</title>
</head><body>
  <article>
    <h1>2026 款伺服电机参数对比</h1>
    <p class="context">以下为样本额定值，输入电压 220 V。</p>
    <table>
      <thead><tr><th>型号</th><th>额定功率 (kW)</th><th>额定扭矩 (N·m)</th><th>重量 (kg)</th></tr></thead>
      <tbody>
        <tr><td>SM-80</td><td>0.75</td><td>2.39</td><td>3.2</td></tr>
        <tr><td>SM-110</td><td>1.5</td><td>4.78</td><td>5.8</td></tr>
        <tr><td>SM-130</td><td>2.0</td><td>—</td><td>8.1</td></tr>
      </tbody>
    </table>
    <p class="source-note">数据出处：厂家 2026 选型样本第 12 页。</p>
  </article>
</body></html>`;

const TABLE_HTML = `<!doctype html>
<html lang="zh-CN"><head>
  <meta charset="utf-8">
  <title>不同负载下的稳态温度</title>
  <meta property="og:site_name" content="试验中心">
</head><body>
  <article>
    <header><p class="source-line">试验中心 · 样机温升报告 / 表 3</p><h1>不同负载下的稳态温度</h1></header>
    <section>
      <h2>表 3　轴承测点温度</h2>
      <p>两组试验使用相同转速和润滑油，温度取稳定后最后 10 分钟的平均值。</p>
      <table>
        <thead>
          <tr>
            <th rowspan="2">试验组</th>
            <th rowspan="2">负载率</th>
            <th colspan="2">测点温度 (°C)</th>
            <th rowspan="2">环境 (°C)</th>
            <th rowspan="2">时长 (min)</th>
          </tr>
          <tr><th>输入侧</th><th>输出侧</th></tr>
        </thead>
        <tbody>
          <tr><td><label><input type="checkbox" checked> A 组</label></td><td>100%</td><td>68.2</td><td>71.5</td><td>25</td><td>60</td></tr>
          <tr><td><label><input type="checkbox" checked> B 组</label></td><td>100%</td><td>72.4</td><td>— *</td><td>25</td><td>60</td></tr>
          <tr><td><label><input type="checkbox"> A 组</label></td><td>50%</td><td>51.3</td><td>54.0</td><td>25</td><td>60</td></tr>
          <tr><td><label><input type="checkbox"> B 组</label></td><td>50%</td><td>53.1</td><td>55.8</td><td>25</td><td>60</td></tr>
        </tbody>
      </table>
      <small>* B 组满载时输出侧测点未采集，原表以「—」表示，不按零值处理。</small>
      <p>注记　B 组满载工况需补测输出侧温度，暂不计算该列差值。</p>
    </section>
  </article>
</body></html>`;

const ARTICLE_NO_TEMPLATE_HTML = `<!doctype html>
<html><head><title>普通行业观察</title></head><body>
  <article>
    <h1>普通行业观察</h1>
    <p>这是一篇普通文章，用来说明表格模板只接管有结构证据的主表，不改变既有文章阅读。</p>
    <p>文中提到了一次价格讨论，但没有商品详情，也没有加购动作或结构化商品数据。</p>
    <table>
      <thead><tr><th>季度</th><th>营收</th><th>备注</th></tr></thead>
      <tbody>
        <tr><td>Q1</td><td>100</td><td>平稳</td></tr>
        <tr><td>Q2</td><td>120</td><td>增长</td></tr>
      </tbody>
    </table>
    <p>表格之后继续正文段落，普通单层表头应保持默认正文和快照。</p>
  </article>
</body></html>`;

describe('三类网页模板：购物', () => {
  it('结构化商品页保留图、选中款式、剪藏时价格与价格条件', () => {
    const doc = parseDoc(PRODUCT_HTML);
    const template = extractClipTemplate(doc, 'https://shop.example.com/product/lamp');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.title).toBe('暮色 M2 蘑菇台灯');
    expect(template.source_line).toContain('木屿家居旗舰店');
    expect(template.subtitle).toContain('雾松绿');
    expect(template.price).toBe('¥ 369');
    expect(template.currency).toBe('CNY');
    const urls = template.images.map((img) => img.url);
    expect(urls).toContain('https://cdn.example.com/lamp-main.jpg');
    expect(urls).toContain('https://cdn.example.com/lamp-side.jpg');
    expect(urls).toContain('https://shop.example.com/img/lamp-detail.jpg');
    expect(template.selected_variant).toEqual(
      expect.arrayContaining([
        { label: '已选款式', value: '插电款' },
        { label: '色温', value: '暖白光 3000 K' },
        { label: '尺寸', value: '直径 28 cm' },
      ]),
    );
    expect(template.selected_variant.some((field) => field.label.includes('配送国家'))).toBe(false);
    expect(template.attributes).toEqual(
      expect.arrayContaining([
        { label: '商品编号', value: 'MY-M2-GN28' },
        { label: '材质', value: '铝制灯罩、钢制底座' },
      ]),
    );
    expect(template.price_conditions.join(' ')).toContain('会员券后 ¥329');
  });

  it('无结构化数据时，主标题 + 可见价格 + 购买动作 + 商品图才启用', () => {
    const template = extractClipTemplate(parseDoc(PRODUCT_DOM_ONLY_HTML), 'https://books.example.com/item/1');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.title).toBe('A Light in the Attic');
    expect(template.price).toBe('£51.77');
    expect(template.images.map((img) => img.url)).toContain('https://books.example.com/media/book.jpg');
    expect(template.attributes).toEqual(
      expect.arrayContaining([{ label: 'Product Type', value: 'Books' }]),
    );

    // 去掉购买动作后证据不足：保留普通正文路径，不生成模板。
    const weak = PRODUCT_DOM_ONLY_HTML.replace(/<form[\s\S]*?<\/form>/, '');
    expect(extractClipTemplate(parseDoc(weak), 'https://books.example.com/item/1')).toBeNull();

    // 结构化商品缺失价格但身份明确且有图/款式/属性等有效字段：保留模板并明确标未提供，不猜价。
    const noPrice = PRODUCT_HTML.replace(/<meta property="product:price:amount"[^>]*>/, '')
      .replace(/"price": "369",\s*"priceCurrency": "CNY"/, '"priceCurrency": "CNY"')
      .replace(/<div class="product-price">[\s\S]*?<\/div>/, '');
    const noPriceTemplate = extractClipTemplate(
      parseDoc(noPrice),
      'https://shop.example.com/product/lamp',
    );
    expect(noPriceTemplate?.kind).toBe('product');
    if (noPriceTemplate?.kind === 'product') {
      expect(noPriceTemplate.price).toBeNull();
      expect(noPriceTemplate.currency).toBeUndefined();
      expect(noPriceTemplate.images.length).toBeGreaterThan(0);
      expect(noPriceTemplate.selected_variant.length).toBeGreaterThan(0);
    }
  });
});

describe('三类网页模板：选型', () => {
  it('列是型号时提取模型、单位、缺值空串与出处，保留多级表头原始网格解析能力', () => {
    const doc = parseDoc(SELECTION_COLUMNS_HTML);
    const table = doc.querySelector('table') as HTMLTableElement;
    const parsed = parseTableDom(table);
    expect(parsed?.rowSelectable).toBe(false);
    const template = extractClipTemplate(doc, 'https://drive.example.com/r-series');
    expect(template?.kind).toBe('selection');
    if (!template || template.kind !== 'selection') return;
    expect(template.title).toBe('R 系列减速机参数对比');
    expect(template.context).toContain('输入转速 1,500 r/min');
    expect(template.models).toEqual([
      { name: 'R63' },
      { name: 'R80', note: '已收藏' },
      { name: 'R100' },
    ]);
    const torque = template.rows.find((row) => row.label.includes('额定输出扭矩'));
    expect(torque).toEqual({ label: '额定输出扭矩 (N·m)', values: ['315', '560', '900'] });
    const mass = template.rows.find((row) => row.label.includes('质量'));
    expect(mass).toEqual({ label: '质量 (kg)', values: ['28', '46', ''] });
    expect(template.provenance.join(' ')).toContain('选型表 4.2');
  });

  it('行是型号时自动转置，保留参数列头单位与原页占位符', () => {
    const template = extractClipTemplate(parseDoc(SELECTION_ROWS_HTML), 'https://drive.example.com/servo');
    expect(template?.kind).toBe('selection');
    if (!template || template.kind !== 'selection') return;
    expect(template.models.map((model) => model.name)).toEqual(['SM-80', 'SM-110', 'SM-130']);
    expect(template.rows.find((row) => row.label.includes('额定扭矩'))?.values).toEqual(['2.39', '4.78', '—']);
    expect(template.rows.find((row) => row.label.includes('额定功率'))).toEqual({
      label: '额定功率 (kW)',
      values: ['0.75', '1.5', '2.0'],
    });
  });
});

describe('三类网页模板：表格', () => {
  it('保留多级表头坐标、行勾选初态、脚注与前后原文', () => {
    const doc = parseDoc(TABLE_HTML);
    const template = extractClipTemplate(doc, 'https://lab.example.com/report');
    expect(template?.kind).toBe('table');
    if (!template || template.kind !== 'table') return;
    expect(template.title).toBe('不同负载下的稳态温度');
    expect(template.heading).toBe('表 3　轴承测点温度');
    expect(template.columns).toBe(6);
    const cells = template.header_cells;
    expect(cells).toEqual(
      expect.arrayContaining([
        { text: '试验组', row: 0, col: 0, colspan: 1, rowspan: 2 },
        { text: '测点温度 (°C)', row: 0, col: 2, colspan: 2, rowspan: 1 },
        { text: '输入侧', row: 1, col: 2, colspan: 1, rowspan: 1 },
        { text: '输出侧', row: 1, col: 3, colspan: 1, rowspan: 1 },
        { text: '时长 (min)', row: 0, col: 5, colspan: 1, rowspan: 2 },
      ]),
    );
    expect(template.row_selectable).toBe(true);
    expect(template.rows.map((row) => row.checked)).toEqual([true, true, false, false]);
    expect(template.rows[1].cells).toEqual(['B 组', '100%', '72.4', '— *', '25', '60']);
    expect(template.footnotes.join(' ')).toContain('不按零值处理');
    expect(template.context_before.join(' ')).toContain('相同转速和润滑油');
    expect(template.context_after.join(' ')).toContain('需补测输出侧温度');
  });

  it('没有多级表头/行勾选的主表不生成模板；侧栏多级表不劫持主表', () => {
    const doc = parseDoc(ARTICLE_NO_TEMPLATE_HTML);
    expect(extractClipTemplate(doc, 'https://news.example.com/a')).toBeNull();

    const side = parseDoc(`<!doctype html><html><body><main>
      <h1>季度观察</h1>
      <table>${'<thead><tr><th>季度</th><th>营收</th></tr></thead><tbody>' + Array.from({ length: 12 }, (_, i) => `<tr><td>Q${i}</td><td>${i}</td></tr>`).join('') + '</tbody>'}</table>
      <aside><table><thead><tr><th rowspan="2">银行</th><th colspan="2">规模</th></tr><tr><th>排名</th><th>市值</th></tr></thead><tbody><tr><td>A</td><td>1</td><td>2</td></tr></tbody></table></aside>
    </main></body></html>`);
    expect(extractClipTemplate(side, 'https://news.example.com/b')).toBeNull();
  });
});

const PRODUCT_RELATED_PRICE_HTML = `<!doctype html>
<html><head>
  <title>主推台灯</title>
  <meta property="og:type" content="product">
  <script type="application/ld+json">
  {
    "@type": "Product",
    "name": "主推台灯",
    "image": ["https://cdn.example.com//width/400/main.jpg"],
    "additionalProperty": [{"name": "材质", "value": "铝"}]
  }
  </script>
</head><body><main>
  <article class="product-detail">
    <div class="product-gallery"><img src="https://cdn.example.com/width/400/main.jpg" alt="主图"></div>
    <h1>主推台灯</h1>
    <p class="subtitle">雾灰</p>
    <dl><dt>材质</dt><dd>铝</dd></dl>
  </article>
  <section class="product-item">
    <h2>推荐商品</h2>
    <span class="price">$19.99</span>
    <p class="discount-note">推荐商品独享优惠券</p>
  </section>
</main></body></html>`;

const PRODUCT_TIERS_HTML = `<!doctype html>
<html><head>
  <title>SparkFun 套件</title>
  <meta property="og:type" content="product">
  <script type="application/ld+json">
  {
    "@type": "Product",
    "name": "SparkFun 套件",
    "image": "https://cdn.example.com/kit.jpg",
    "offers": {"@type": "Offer", "price": "96.5", "priceCurrency": "USD"}
  }
  </script>
</head><body><main>
  <article class="product-detail">
    <div class="product-gallery"><img src="https://cdn.example.com/kit.jpg" alt="套件"></div>
    <h1>SparkFun 套件</h1>
    <div class="product-price"><strong>$96.5</strong></div>
    <div class="price-breaks">
      <table>
        <thead><tr><th>数量</th><th>价格 (USD)</th></tr></thead>
        <tbody>
          <tr><td>1+</td><td>$96.50 USD</td></tr>
          <tr><td>10+</td><td>$92.00 USD</td></tr>
        </tbody>
      </table>
    </div>
    <p class="quantity-note">批量数量按上方阶梯价计价，币种 USD。</p>
  </article>
  <section class="product-item">
    <span class="price">$12.00</span>
    <p class="coupon-note">其他商品满减券</p>
  </section>
</main></body></html>`;

const PRODUCT_IMAGE_URLS_HTML = `<!doctype html>
<html><head>
  <title>签名图商品</title>
  <meta property="og:type" content="product">
  <script type="application/ld+json">
  {
    "@type": "Product",
    "name": "签名图商品",
    "image": [
      "https://cdn.example.com//970x728/main.jpg",
      "https://cdn.example.com/media/signed.jpg?X-Amz-Signature=abc&X-Amz-Expires=60"
    ],
    "offers": {"@type": "Offer", "price": "20", "priceCurrency": "USD"}
  }
  </script>
</head><body><article class="product-detail">
  <div class="product-gallery">
    <img src="https://cdn.example.com/970x728/main.jpg" alt="重复主图">
    <img src="https://cdn.example.com//970x728/detail.jpg" alt="细节">
    <img src="https://cdn.example.com/media/signed.jpg?X-Amz-Signature=abc&X-Amz-Expires=60" alt="同签名">
    <img src="https://cdn.example.com/media/signed.jpg?X-Amz-Signature=def&X-Amz-Expires=60" alt="另一签名">
  </div>
  <h1>签名图商品</h1>
  <div class="product-price"><span>$20.00</span></div>
</article></body></html>`;

const PRODUCT_COMPARISON_GALLERY_HTML = `<!doctype html>
<html><head>
  <title>行星减速电机</title>
  <meta property="og:type" content="product">
  <script type="application/ld+json">
  {"@type":"Product","name":"行星减速电机","image":"https://cdn.example.com/gallery/main.jpg","offers":{"@type":"Offer","price":"30","priceCurrency":"USD"}}
  </script>
</head><body><div id="main">
  <h1>行星减速电机</h1>
  <form action="/cart/add"><button type="submit">Add to cart</button></form>
  <div class="product_top">
    <span class="product_top_pictures"><img src="https://cdn.example.com/gallery/main.jpg" alt="主图"></span>
  </div>
  <div class="tab_page">
    <h2>Overview</h2>
    <table class="picture_with_caption"><tr><td><img src="https://cdn.example.com/gallery/detail-1.jpg" alt="细节一"></td></tr></table>
    <h2>Versions</h2>
    <div class="content-wrapping-blocks-centered">
      <table class="side_by_side_pics"><tr><td><table><tr><td><img src="https://cdn.example.com/other/version.jpg" alt="其他版本"></td></tr></table></td></tr></table>
    </div>
    <table class="active_controller_comparison"><tr><th><a href="/p/2"><img src="https://cdn.example.com/other/compare-1.jpg" alt="对比一"></a></th></tr></table>
  </div>
  <div id="footer"><p class="share"><img src="https://cdn.example.com/assets/printer.png" alt=""></p></div>
</div>
<div id="right_col"><table class="linkable_item_list"><tr><td><img src="https://cdn.example.com/other/right.jpg" alt="右侧推荐"></td></tr></table></div>
</body></html>`;

const SELECTION_DUP_HEADER_HTML = `<!doctype html>
<html><head><title>Comparison of Widgets</title></head><body>
  <article>
    <h1>Comparison of Widgets</h1>
    <section>
      <h2>File format support</h2>
      <p class="note">See comparison of file formats for details on the file formats.</p>
      <p>The most notable formats are:</p>
      <ul>
        <li>.xyz is a free and open widget format used by most readers.</li>
        <li>.abc is a legacy widget format used by older readers.</li>
      </ul>
      <table><tbody>
        <tr><th rowspan="2">Maker</th><th rowspan="2">Model</th><th colspan="2">Specifications</th></tr>
        <tr><th>Weight (g)</th><th>Battery (h)</th></tr>
        <tr><td>Acme</td><td>W-1</td><td>120</td><td>10</td></tr>
        <tr><td>Acme</td><td>W-2</td><td>140</td><td>12</td></tr>
        <tr><td>Beta</td><td>B-9</td><td>150</td><td>9</td></tr>
        <tr><th rowspan="2">Maker</th><th rowspan="2">Model</th><th colspan="2">Specifications</th></tr>
        <tr><th>Weight (g)</th><th>Battery (h)</th></tr>
      </tbody></table>
      <p class="source-note">此清单只覆盖已停产的小型型号。</p>
    </section>
  </article>
</body></html>`;

describe('复核回归：价格缺失、价格条件、图片归属与 URL 安全', () => {
  it('缺失价格的主商品保留模板并标未提供，不误采推荐商品价格或优惠', () => {
    const template = extractClipTemplate(parseDoc(PRODUCT_RELATED_PRICE_HTML), 'https://shop.example.com/lamp');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.title).toBe('主推台灯');
    expect(template.price).toBeNull();
    expect(template.images.map((img) => img.url)).toEqual(['https://cdn.example.com/width/400/main.jpg']);
    expect(template.price_conditions).toEqual([]);
    expect(template.attributes).toEqual(expect.arrayContaining([{ label: '材质', value: '铝' }]));
  });

  it('阶梯价与数量条件保留原页证据与币种，不误采其他商品条件', () => {
    const template = extractClipTemplate(parseDoc(PRODUCT_TIERS_HTML), 'https://shop.example.com/kit');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.price).toBe('$96.5');
    expect(template.currency).toBe('USD');
    expect(template.price_conditions.join('\n')).toContain('数量 · 价格 (USD)');
    expect(template.price_conditions.join('\n')).toContain('1+ · $96.50 USD');
    expect(template.price_conditions.join('\n')).toContain('10+ · $92.00 USD');
    expect(template.price_conditions.join('\n')).toContain('批量数量按上方阶梯价计价');
    expect(template.price_conditions.join('\n')).not.toContain('其他商品');
  });

  it('重复斜杠输出清理为干净地址，签名 URL 原样保留且不同签名不合并', () => {
    const template = extractClipTemplate(parseDoc(PRODUCT_IMAGE_URLS_HTML), 'https://shop.example.com/signed');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    const urls = template.images.map((img) => img.url);
    expect(urls).toEqual([
      'https://cdn.example.com/970x728/main.jpg',
      'https://cdn.example.com/media/signed.jpg?X-Amz-Signature=abc&X-Amz-Expires=60',
      'https://cdn.example.com/970x728/detail.jpg',
      'https://cdn.example.com/media/signed.jpg?X-Amz-Signature=def&X-Amz-Expires=60',
    ]);
  });

  it('商品画廊只保留当前商品图片，排除对比产品、其他版本、页脚与右侧推荐', () => {
    const template = extractClipTemplate(
      parseDoc(PRODUCT_COMPARISON_GALLERY_HTML),
      'https://shop.example.com/motor',
    );
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.images.map((img) => img.url)).toEqual([
      'https://cdn.example.com/gallery/main.jpg',
      'https://cdn.example.com/gallery/detail-1.jpg',
    ]);
  });
});

describe('复核回归：选型重复表头与无关格式说明、表格前文顺序', () => {
  it('tbody 末尾重复表头不生成伪型号，格式说明不进入选型上下文/出处', () => {
    const doc = parseDoc(SELECTION_DUP_HEADER_HTML);
    const template = extractClipTemplate(doc, 'https://specs.example.com/widgets');
    expect(template?.kind).toBe('selection');
    if (!template || template.kind !== 'selection') return;
    expect(template.models).toEqual([
      { name: 'Acme · W-1' },
      { name: 'Acme · W-2' },
      { name: 'Beta · B-9' },
    ]);
    expect(template.models.some((model) => model.name === 'Maker · Model')).toBe(false);
    expect(template.context).toBeUndefined();
    expect(template.provenance.join('\n')).not.toMatch(/file formats|most notable formats|\.xyz|\.abc/i);
    expect(template.provenance.join('\n')).toContain('此清单只覆盖已停产的小型型号');
  });

  it('表格前文按原文档顺序保留多段文本', () => {
    const html = `<!doctype html><html><head><title>报告</title></head><body><main>
      <h1>报告</h1>
      <section>
        <p>第一段：试验背景。</p>
        <p>第二段：试验方法。</p>
        <table>
          <thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead>
          <tbody><tr><td>A</td><td>1</td><td>2</td></tr></tbody>
        </table>
        <p>第三段：表后注记。</p>
      </section>
    </main></body></html>`;
    const template = extractClipTemplate(parseDoc(html), 'https://lab.example.com/report');
    expect(template?.kind).toBe('table');
    if (!template || template.kind !== 'table') return;
    expect(template.context_before).toEqual(['第一段：试验背景。', '第二段：试验方法。']);
    expect(template.context_after).toEqual(['第三段：表后注记。']);
  });
});

const PRODUCT_PRICE_NOTE_HTML = `<!doctype html>
<html><head>
  <title>非表格价格注记商品</title>
  <meta property="og:type" content="product">
  <meta property="og:site_name" content="注记商店">
  <script type="application/ld+json">
  {"@type":"Product","name":"非表格价格注记商品","image":"https://cdn.example.com/note-main.jpg","offers":{"@type":"Offer","price":"20.00","priceCurrency":"USD"}}
  </script>
</head><body><main>
  <article class="product-detail">
    <h1>非表格价格注记商品</h1>
    <div class="product-gallery"><img src="https://cdn.example.com/note-main.jpg" alt="主图"></div>
    <div class="product-price">$20.00 USD</div>
    <div class="price-note">$20.00 USD</div>
    <div class="price-note">USD 20.00</div>
    <div class="price-note">€18.50</div>
    <div class="price-note">usd 21.00</div>
    <div class="price-note">abc 22.00</div>
    <div class="price-note">foo 23.00</div>
    <form action="/cart/add"><button type="submit">Add to cart</button></form>
    <section class="related-products">
      <div class="price-note">$19.99 USD</div>
      <div class="discount-note">推荐商品优惠券</div>
    </section>
  </article>
</main></body></html>`;

const ORDERED_TABLE_CONTEXT_HTML = `<!doctype html>
<html><head><title>表格前文顺序</title></head><body><main>
  <h1>表格前文顺序</h1>
  <section>
    <div class="intro"><p>First paragraph</p><p>Second paragraph</p></div>
    <ul class="steps"><li>Third item</li><li>Fourth item</li></ul>
    <table>
      <thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead>
      <tbody><tr><td>A</td><td>1</td><td>2</td></tr></tbody>
    </table>
  </section>
</main></body></html>`;

const ORDERED_SELECTION_CONTEXT_HTML = `<!doctype html>
<html><head><title>R 系列减速机参数对比</title></head><body><article>
  <h1>R 系列减速机参数对比</h1>
  <section>
    <div class="context-block"><p>工况 First：输入 1500 r/min。</p><p>工况 Second：连续运行。</p></div>
    <table>
      <thead><tr><th>参数</th><th>R63</th><th>R80</th></tr></thead>
      <tbody>
        <tr><td>质量 (kg)</td><td>28</td><td>46</td></tr>
        <tr><td>速比 i</td><td>25</td><td>25</td></tr>
      </tbody>
    </table>
  </section>
</article></body></html>`;

const POLOLU_LIKE_HTML = `<!doctype html>
<html><head>
  <title>高功率电机驱动</title>
  <meta property="og:type" content="product">
  <meta property="og:site_name" content="Pololu">
  <script type="application/ld+json">
  {"@type":"Product","name":"高功率电机驱动","image":"https://a.pololu-files.com/picture/0J2213.600x480.jpg?3776da824fe536ecf32b1f70c37efa0d","offers":{"@type":"Offer","price":"126.16","priceCurrency":"USD"}}
  </script>
</head><body><main id="main">
  <h1>高功率电机驱动</h1>
  <span class="price">$126.16</span>
  <form action="/cart/add"><button type="submit">Add to cart</button></form>
  <span class="product_top_pictures">
    <a class="noscript-fallback" href="https://a.pololu-files.com/picture/0J2213.1200.jpg?3776da824fe536ecf32b1f70c37efa0d">
      <img id="main_picture_img" alt="" data-picture-id="0J2213"
        data-gallery-pictures='[{"id":"0J2213","url_tiny":"https://a.pololu-files.com/picture/0J2213.98x98.jpg?3776da824fe536ecf32b1f70c37efa0d","url_medium":"https://a.pololu-files.com/picture/0J2213.600x480.jpg?3776da824fe536ecf32b1f70c37efa0d","url_full":"https://a.pololu-files.com/picture/0J2213.1200.jpg?3776da824fe536ecf32b1f70c37efa0d"}]'
        src="https://a.pololu-files.com/picture/0J2213.600x480.jpg?3776da824fe536ecf32b1f70c37efa0d" />
    </a>
  </span>
  <div class="tab_page">
    <table class="picture_with_caption"><tr><td>
      <a class="noscript-fallback" href="https://a.pololu-files.com/picture/0J2223.1200.jpg?fa5a975818f89cd21ce0f2dd6c934fad">
        <img alt="尺寸说明" src="https://a.pololu-files.com/picture/0J2223.220.jpg?fa5a975818f89cd21ce0f2dd6c934fad" />
      </a>
    </td></tr></table>
    <table class="picture_with_caption"><tr><td>
      <a class="noscript-fallback" href="https://a.pololu-files.com/picture/OTHER.1200.jpg?badbad">
        <img alt="独立说明图" src="https://a.pololu-files.com/picture/0J2224.400.jpg?f46ade514bf6c35c2a58ecc6b31b0419" />
      </a>
    </td></tr></table>
  </div>
</main></body></html>`;

describe('复核二轮：价格注记、容器顺序、限额预检与高分辨率原图', () => {
  it('普通非表格 price-note 保留纯金额与三字币种，不误采推荐商品干扰', () => {
    const template = extractClipTemplate(
      parseDoc(PRODUCT_PRICE_NOTE_HTML),
      'https://shop.example.com/note',
    );
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.price).toBe('$20.00');
    expect(template.currency).toBe('USD');
    expect(template.price_conditions).toEqual(
      expect.arrayContaining(['$20.00 USD', 'USD 20.00', '€18.50', 'usd 21.00']),
    );
    expect(template.price_conditions.join('\n')).not.toContain('19.99');
    expect(template.price_conditions.join('\n')).not.toContain('推荐商品');
    expect(template.price_conditions.join('\n')).not.toContain('abc 22.00');
    expect(template.price_conditions.join('\n')).not.toContain('foo 23.00');

    // 主价格文本本身为小写 usd 21.00 时也能识别并保留原格式，币种推断为 USD。
    const domOnly = PRODUCT_DOM_ONLY_HTML.replace(
      '<p class="price_color">£51.77</p>',
      '<p class="price_color">usd 21.00</p>',
    );
    const lower = extractClipTemplate(parseDoc(domOnly), 'https://books.example.com/item/usd');
    expect(lower?.kind).toBe('product');
    if (lower?.kind === 'product') {
      expect(lower.price).toBe('usd 21.00');
      expect(lower.currency).toBe('USD');
    }
  });

  it('同一容器多段/多列表项及多个兄弟混排都保持原文档顺序', () => {
    const table = extractClipTemplate(
      parseDoc(ORDERED_TABLE_CONTEXT_HTML),
      'https://lab.example.com/ordered-table',
    );
    expect(table?.kind).toBe('table');
    if (!table || table.kind !== 'table') return;
    expect(table.context_before).toEqual([
      'First paragraph',
      'Second paragraph',
      'Third item',
      'Fourth item',
    ]);

    const mixed = extractClipTemplate(
      parseDoc(
        `<!doctype html><html><head><title>混合兄弟顺序</title></head><body><main><h1>混合兄弟顺序</h1><section>
          <p>Alpha</p>
          <div class="intro"><p>Beta</p><p>Gamma</p></div>
          <ul><li>Delta</li></ul>
          <table><thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead><tbody><tr><td>A</td><td>1</td><td>2</td></tr></tbody></table>
        </section></main></body></html>`,
      ),
      'https://lab.example.com/mixed',
    );
    expect(mixed?.kind).toBe('table');
    if (!mixed || mixed.kind !== 'table') return;
    expect(mixed.context_before).toEqual(['Alpha', 'Beta', 'Gamma', 'Delta']);

    const selection = extractClipTemplate(
      parseDoc(ORDERED_SELECTION_CONTEXT_HTML),
      'https://specs.example.com/ordered-selection',
    );
    expect(selection?.kind).toBe('selection');
    if (!selection || selection.kind !== 'selection') return;
    expect(selection.context).toBe('工况 First：输入 1500 r/min。');
    expect(selection.provenance).toContain('工况 Second：连续运行。');
  });

  it('4001 字符 brand.name 触发最终预检：模板整份放弃，不改写字段且正文与快照保留', async () => {
    const longBrand = 'B'.repeat(4001);
    const html = `<!doctype html><html><head>
      <title>超长品牌商品</title>
      <meta property="og:type" content="product">
      <meta property="og:site_name" content="商家">
      <script type="application/ld+json">
      {"@type":"Product","name":"超长品牌商品","brand":{"@type":"Brand","name":"${longBrand}"},"image":["https://cdn.example.com/main.jpg"],"offers":{"@type":"Offer","price":"20.00","priceCurrency":"USD"}}
      </script>
    </head><body><main><article class="product-detail">
      <h1>超长品牌商品</h1>
      <p>正文段落仍然完整保留。</p>
      <div class="product-gallery"><img src="https://cdn.example.com/main.jpg" alt="主图"></div>
      <div class="product-price">$20.00 USD</div>
      <form action="/cart/add"><button type="submit">Add to cart</button></form>
    </article></main></body></html>`;
    expect(
      extractClipTemplate(parseDoc(html), 'https://shop.example.com/long-brand'),
    ).toBeNull();

    const result = await extractArticleFromHtml(
      'https://shop.example.com/long-brand',
      '超长品牌商品',
      html,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.template).toBeUndefined();
    expect(result.article.markdown).toContain('正文段落仍然完整保留');
    expect(result.article.snapshotHtml).toContain('超长品牌商品');
    const payload = buildExtractedArticlePayload(
      {
        ...result.article,
        title: result.article.title,
        author: result.article.author,
        published_at: result.article.published_at,
        excerpt: result.article.excerpt,
        site: result.article.site,
        cover: result.article.cover,
        wordCount: result.article.wordCount,
      },
      { url: 'https://shop.example.com/long-brand', title: '超长品牌商品' },
      {},
    );
    expect('template' in payload.article).toBe(false);

    const longAlt = 'A'.repeat(4001);
    const domOnly = PRODUCT_DOM_ONLY_HTML.replace('alt="书封"', `alt="${longAlt}"`);
    expect(
      extractClipTemplate(parseDoc(domOnly), 'https://books.example.com/item/long-alt'),
    ).toBeNull();

    const signedUrl = `https://cdn.example.com/img/main.jpg?X-Amz-Signature=${'s'.repeat(4001)}`;
    const template: ProductTemplate = {
      kind: 'product',
      title: 't',
      source_line: 's'.repeat(4001),
      price: '$20.00 USD',
      currency: 'USD',
      price_conditions: [],
      images: [{ url: signedUrl, alt: longAlt }],
      selected_variant: [],
      attributes: [],
    };
    expect(validateTemplateLimits(template)).toBe(false);
    expect(template.source_line).toHaveLength(4001);
    expect(template.price).toBe('$20.00 USD');
    expect(template.images[0]?.url).toBe(signedUrl);
    expect(validateTemplateLimits({ ...template, source_line: '', images: [{ url: signedUrl }] })).toBe(false);

    const fields = Array.from({ length: 65 }, (_, i) => ({ label: `L${i}`, value: 'v' }));
    expect(
      validateTemplateLimits({ ...template, source_line: '', images: [], selected_variant: fields }),
    ).toBe(false);
    expect(
      validateTemplateLimits({
        ...template,
        source_line: '',
        images: [],
        selected_variant: fields.slice(0, 64),
      }),
    ).toBe(true);

    const selection: SelectionTemplate = {
      kind: 'selection',
      title: '选型',
      models: [{ name: 'M1' }, { name: 'M2' }],
      rows: [{ label: '参数', values: ['1', '2'] }],
      provenance: Array.from({ length: 12 }, (_, i) => `出处 ${i}`),
    };
    expect(validateTemplateLimits(selection)).toBe(true);
    expect(
      validateTemplateLimits({ ...selection, provenance: [...selection.provenance, '超限'] }),
    ).toBe(false);

    const table: TableTemplate = {
      kind: 'table',
      title: '表格',
      columns: 2,
      header_cells: [
        { text: 'A', row: 0, col: 0, colspan: 1, rowspan: 1 },
        { text: 'B', row: 0, col: 1, colspan: 1, rowspan: 1 },
      ],
      rows: [{ cells: ['1', '2'], checked: false }],
      row_selectable: false,
      footnotes: Array.from({ length: 20 }, (_, i) => `脚注 ${i}`),
      context_before: Array.from({ length: 12 }, (_, i) => `前文 ${i}`),
      context_after: [],
    };
    expect(validateTemplateLimits(table)).toBe(true);
    expect(
      validateTemplateLimits({ ...table, footnotes: [...table.footnotes, '超限'] }),
    ).toBe(false);
    expect(
      validateTemplateLimits({
        ...table,
        context_before: [...table.context_before, '超限'],
      }),
    ).toBe(false);
    expect(
      validateTemplateLimits({
        ...table,
        header_cells: [{ ...table.header_cells[0]!, col: 2 }],
      }),
    ).toBe(false);
  });

  it('重复表头只剔除真正匹配的表头行，合法全 th 数据行保留', () => {
    const html = `<!doctype html><html><body>
      <table><tbody>
        <tr><th>Item</th><th>Qty</th><th>Status</th></tr>
        <tr><td>A</td><td>1</td><td>OK</td></tr>
        <tr><th>B</th><th>2</th><th>Pending</th></tr>
        <tr><th>Item</th><th>Qty</th><th>Status</th></tr>
      </tbody></table>
    </body></html>`;
    const table = parseDoc(html).querySelector('table') as HTMLTableElement;
    const parsed = parseTableDom(table);
    expect(parsed).not.toBeNull();
    expect(parsed?.rows.map((row) => row.cells)).toEqual([
      ['A', '1', 'OK'],
      ['B', '2', 'Pending'],
    ]);
  });

  it('Pololu 说明图优先同图 1200 原图并保留签名；不归属链接降级回原 img.src', () => {
    const template = extractClipTemplate(
      parseDoc(POLOLU_LIKE_HTML),
      'https://www.pololu.com/product/1457',
    );
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.images.map((image) => image.url)).toEqual([
      'https://a.pololu-files.com/picture/0J2213.1200.jpg?3776da824fe536ecf32b1f70c37efa0d',
      'https://a.pololu-files.com/picture/0J2223.1200.jpg?fa5a975818f89cd21ce0f2dd6c934fad',
      'https://a.pololu-files.com/picture/0J2224.400.jpg?f46ade514bf6c35c2a58ecc6b31b0419',
    ]);
    expect(template.images.some((image) => image.url.includes('OTHER.1200'))).toBe(false);
    expect(template.images[1]?.alt).toBe('尺寸说明');
  });
});

describe('普通文章与载荷集成', () => {
  it('普通文章不带 template 字段，正文与快照路径保持原样', async () => {
    const result = await extractArticleFromHtml('https://news.example.com/a', '普通行业观察', ARTICLE_NO_TEMPLATE_HTML);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.template).toBeUndefined();
    expect(result.article.snapshotHtml).toContain('普通行业观察');
    const payload = buildExtractedArticlePayload(
      { ...result.article, title: result.article.title, author: result.article.author, published_at: result.article.published_at, excerpt: result.article.excerpt, site: result.article.site, cover: result.article.cover, wordCount: result.article.wordCount },
      { url: 'https://news.example.com/a', title: '普通行业观察' },
      {},
    );
    expect('template' in payload.article).toBe(false);
  });

  it('商品模板经载荷进入 article.template，模板图片进入下载计划', async () => {
    const result = await extractArticleFromHtml(
      'https://shop.example.com/product/lamp',
      '暮色 M2 蘑菇台灯',
      PRODUCT_HTML,
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.template?.kind).toBe('product');
    const payload = buildArticlePayload(
      {
        url: 'https://shop.example.com/product/lamp',
        title: '暮色 M2 蘑菇台灯',
        site: 'shop.example.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      {
        markdown: result.article.markdown,
        html: result.article.html,
        text: result.article.text,
        cover: result.article.cover,
        inlineImages: [], // 即便调用方没有预并入模板图片，计划也要补上
        template: result.article.template,
      },
    );
    expect(payload.article.template?.kind).toBe('product');
    const urls = payload.images.map((image) => image.url);
    expect(urls).toContain('https://cdn.example.com/lamp-main.jpg');
    expect(urls).toContain('https://shop.example.com/img/lamp-detail.jpg');
  });

  it('模板图与正文同址时只进入载荷一次，失败图计数不重复', () => {
    const url = 'https://cdn.example.com/shared-template.jpg';
    const template: ProductTemplate = {
      kind: 'product',
      title: '共享图商品',
      price: '$20.00 USD',
      currency: 'USD',
      price_conditions: [],
      images: [{ url }],
      selected_variant: [],
      attributes: [],
    };
    const payload = buildArticlePayload(
      {
        url: 'https://shop.example.com/shared',
        title: '共享图商品',
        site: 'shop.example.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      {
        markdown: `![共享图](${url})`,
        html: `<p><img src="${url}" alt="共享图"></p>`,
        text: '共享图',
        cover: null,
        inlineImages: [url, url],
        template,
      },
    );
    expect(payload.images.filter((image) => image.url === url)).toHaveLength(1);
  });

  it('载荷边界预检拒绝超限模板但保留正文与快照，不夹带模板图片下载', () => {
    const invalid: ProductTemplate = {
      kind: 'product',
      title: '超限模板',
      source_line: 's'.repeat(4001),
      price: '$20.00 USD',
      currency: 'USD',
      price_conditions: [],
      images: [{ url: 'https://cdn.example.com/only-template.jpg' }],
      selected_variant: [],
      attributes: [],
    };
    const payload = buildArticlePayload(
      {
        url: 'https://shop.example.com/overlimit',
        title: '超限模板',
        site: 'shop.example.com',
        author: null,
        published_at: null,
        excerpt: null,
      },
      {
        markdown: '正常正文仍然保留',
        html: '<!doctype html><html><body><p>正常正文仍然保留</p></body></html>',
        text: '正常正文仍然保留',
        cover: null,
        inlineImages: [],
        template: invalid,
      },
    );
    expect(payload.article.markdown).toBe('正常正文仍然保留');
    expect(payload.article.html).toContain('正常正文仍然保留');
    expect('template' in payload.article).toBe(false);
    expect(payload.images.map((image) => image.url)).not.toContain(
      'https://cdn.example.com/only-template.jpg',
    );
  });
});

const SELECTION_SMALL_NOTE_HEADER_HTML = `<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><title>R 系列减速机参数对比</title>
<meta property="og:site_name" content="北辰传动"></head><body>
  <article><header><h1>R 系列减速机参数对比</h1></header>
    <section>
      <h2>File format support</h2>
      <p class="format-note">See comparison of file formats for details on the file formats.</p>
      <p class="context">原页工况为输入转速 1,500 r/min，速比 25，连续运行。以下为厂家样本中的额定值。</p>
      <table><thead><tr><th>参数</th><th>R63</th><th>R80 <small>已收藏</small></th><th>R100</th></tr></thead>
      <tbody>
        <tr><td>速比 i</td><td>25</td><td>25</td><td>25</td></tr>
        <tr><td>输出转速 (r/min)</td><td>60</td><td>60</td><td>60</td></tr>
        <tr><td>额定输出扭矩 (N·m)</td><td>315</td><td>560</td><td>900</td></tr>
        <tr><td>输出轴径 (mm)</td><td>35</td><td>45</td><td>55</td></tr>
        <tr><td>中心高 (mm)</td><td>112</td><td>140</td><td>160</td></tr>
        <tr><td>质量 (kg)</td><td>28</td><td>46</td><td></td></tr>
        <tr><th>参数</th><th>R63</th><th>R80</th><th>R100</th></tr>
      </tbody></table>
      <p class="source-note">扭矩、输出转速与速比来自选型表 4.2；输出轴径与中心高来自外形尺寸表 4.3；R100 质量原页未列，留空。</p>
    </section>
  </article>
</body></html>`;

function productWithPriceNotesHtml(notes: string[]): string {
  const noteNodes = notes
    .map((text) => `<div class="price-note">${text}</div>`)
    .join('');
  return `<!doctype html><html><head><title>价格条件临界商品</title>
  <meta property="og:type" content="product">
  <meta property="og:site_name" content="注记商店">
  <script type="application/ld+json">${JSON.stringify({
    '@type': 'Product',
    name: '价格条件临界商品',
    image: ['https://cdn.example.com/notes.jpg'],
    offers: { '@type': 'Offer', price: '20.00', priceCurrency: 'USD' },
  })}</script>
  </head><body><main><article class="product-detail">
    <h1>价格条件临界商品</h1>
    <p>正文段落需要完整保留。</p>
    <div class="product-gallery"><img src="https://cdn.example.com/notes.jpg" alt="主图"></div>
    <div class="product-price">$20.00 USD</div>
    ${noteNodes}
    <form action="/cart/add"><button type="submit">Add to cart</button></form>
  </article></main></body></html>`;
}

describe('复核三轮：附注差异重复表头与业务数量超限整体回退', () => {
  it('R80 带 small 附注时，末尾无附注的重复表头仍可靠识别，落盘恰好 6 行', () => {
    const template = extractClipTemplate(
      parseDoc(SELECTION_SMALL_NOTE_HEADER_HTML),
      'https://specs.example.com/r-series',
    );
    expect(template?.kind).toBe('selection');
    if (!template || template.kind !== 'selection') return;
    expect(template.models).toEqual([
      { name: 'R63' },
      { name: 'R80', note: '已收藏' },
      { name: 'R100' },
    ]);
    expect(template.rows).toEqual([
      { label: '速比 i', values: ['25', '25', '25'] },
      { label: '输出转速 (r/min)', values: ['60', '60', '60'] },
      { label: '额定输出扭矩 (N·m)', values: ['315', '560', '900'] },
      { label: '输出轴径 (mm)', values: ['35', '45', '55'] },
      { label: '中心高 (mm)', values: ['112', '140', '160'] },
      { label: '质量 (kg)', values: ['28', '46', ''] },
    ]);
    expect(template.rows.some((row) => row.label === '参数')).toBe(false);
  });

  it('10 个不同 price-note 属于真正超限，整份模板回退普通正文与快照', async () => {
    const ten = Array.from({ length: 10 }, (_, i) => `优惠券 ${i + 1}：满 ${100 + i} 减 ${10 + i} 元`);
    const html = productWithPriceNotesHtml(ten);
    expect(extractClipTemplate(parseDoc(html), 'https://shop.example.com/tens')).toBeNull();
    const article = await extractArticleFromHtml(
      'https://shop.example.com/tens',
      '价格条件临界商品',
      html,
    );
    expect(article.ok).toBe(true);
    if (!article.ok) return;
    expect(article.article.template).toBeUndefined();
    expect(article.article.markdown).toContain('正文段落需要完整保留');
    expect(article.article.snapshotHtml).toContain('正文段落需要完整保留');
    expect(article.article.snapshotHtml).toContain('优惠券 10');
  });

  it('8 条价格条件临界通过、9 条去重后 8 条通过、9 条不同则回退', () => {
    const eight = Array.from({ length: 8 }, (_, i) => `优惠券 ${i + 1}：满 ${100 + i} 减 ${10 + i} 元`);
    const t8 = extractClipTemplate(
      parseDoc(productWithPriceNotesHtml(eight)),
      'https://shop.example.com/notes-8',
    );
    expect(t8?.kind).toBe('product');
    if (t8?.kind === 'product') expect(t8.price_conditions).toEqual(eight);

    const nineWithDup = [...eight, eight[0]!];
    const tDup = extractClipTemplate(
      parseDoc(productWithPriceNotesHtml(nineWithDup)),
      'https://shop.example.com/notes-dup',
    );
    expect(tDup?.kind).toBe('product');
    if (tDup?.kind === 'product') expect(tDup.price_conditions).toEqual(eight);

    const nine = [...eight, '优惠券 9：满 200 减 30 元'];
    expect(
      extractClipTemplate(
        parseDoc(productWithPriceNotesHtml(nine)),
        'https://shop.example.com/notes-9',
      ),
    ).toBeNull();
  });
});

describe('复核四轮：编号图片、srcset、选型首列表头、装饰词与宽表 colspan', () => {
  const responsiveProduct = (galleryHtml: string): string => `<!doctype html>
<html><head><title>护眼台灯</title></head><body>
  <article class="product_page">
    <div id="product_gallery">${galleryHtml}</div>
    <div class="product_main">
      <h1>护眼台灯</h1>
      <p class="price_color">$19.99</p>
      <form action="/cart/add"><button type="submit">Add to cart</button></form>
    </div>
  </article>
</body></html>`;

  it('IMG_1001/photo-123 等编号图片不被当成同图尺寸变体丢弃或错升级', () => {
    const doc = parseDoc(
      responsiveProduct(`
        <a href="https://cdn.example.com/gallery/IMG_1002.jpg"><img src="https://cdn.example.com/gallery/IMG_1001.jpg" alt="主图"></a>
        <img src="https://cdn.example.com/gallery/IMG_1003.jpg" alt="细节">
        <img src="https://cdn.example.com/gallery/photo-123.jpg" alt="场景一">
        <img src="https://cdn.example.com/gallery/photo-124.jpg" alt="场景二">`),
    );
    const template = extractClipTemplate(doc, 'https://shop.example.com/lamp');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.images.map((image) => image.url)).toEqual([
      'https://cdn.example.com/gallery/IMG_1001.jpg',
      'https://cdn.example.com/gallery/IMG_1003.jpg',
      'https://cdn.example.com/gallery/photo-123.jpg',
      'https://cdn.example.com/gallery/photo-124.jpg',
    ]);
  });

  it('响应式图片按 srcset 取最大候选，占位 src 不压过 srcset 且逗号 URL 不被切断', () => {
    const responsive = extractClipTemplate(
      parseDoc(
        responsiveProduct(
          '<img src="/img/small-400.jpg" srcset="/img/small-400.jpg 400w, /img/big-1600.jpg 1600w" alt="正面">',
        ),
      ),
      'https://shop.example.com/lamp',
    );
    expect(responsive?.kind).toBe('product');
    if (!responsive || responsive.kind !== 'product') return;
    expect(responsive.images.map((image) => image.url)).toEqual([
      'https://shop.example.com/img/big-1600.jpg',
    ]);

    const cloudinaryUrl =
      'https://res.cloudinary.com/demo/image/upload/c_fill,w_1600,h_1600/a.jpg';
    const cloudinary = extractClipTemplate(
      parseDoc(
        responsiveProduct(
          `<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" srcset="https://res.cloudinary.com/demo/image/upload/c_fill,w_400,h_400/a.jpg 400w, ${cloudinaryUrl} 1600w" alt="正面">`,
        ),
      ),
      'https://shop.example.com/lamp',
    );
    expect(cloudinary?.kind).toBe('product');
    if (!cloudinary || cloudinary.kind !== 'product') return;
    expect(cloudinary.images.map((image) => image.url)).toEqual([cloudinaryUrl]);
  });

  it('首列表头是「产品」但表体首列是参数名时保持列是型号，不整体转置', () => {
    const html = `<!doctype html><html><head><title>电机型号对比</title></head><body><article>
      <h1>电机型号对比</h1>
      <table>
        <thead><tr><th>产品</th><th>型号 A</th><th>型号 B</th></tr></thead>
        <tbody>
          <tr><td>价格</td><td>$199</td><td>$299</td></tr>
          <tr><td>重量</td><td>1.2 kg</td><td>1.8 kg</td></tr>
        </tbody>
      </table>
    </article></body></html>`;
    const template = extractClipTemplate(parseDoc(html), 'https://shop.example.com/compare');
    expect(template?.kind).toBe('selection');
    if (!template || template.kind !== 'selection') return;
    expect(template.models.map((model) => model.name)).toEqual(['型号 A', '型号 B']);
    expect(template.rows.map((row) => row.label)).toEqual(['价格', '重量']);
    expect(template.rows[0]?.values).toEqual(['$199', '$299']);
  });

  it('商品图片装饰过滤不因 alt 或文件名中的 star/share/payment/compare 误删主图', () => {
    const doc = parseDoc(
      responsiveProduct(`
        <img src="https://cdn.example.com/star-lamp.jpg" alt="Star Wars 手办">
        <img src="https://cdn.example.com/share-card.jpg" alt="Compare with old model">
        <img src="https://cdn.example.com/payment-guide.jpg" alt="付款说明">`),
    );
    const template = extractClipTemplate(doc, 'https://shop.example.com/lamp');
    expect(template?.kind).toBe('product');
    if (!template || template.kind !== 'product') return;
    expect(template.images.map((image) => image.url)).toEqual([
      'https://cdn.example.com/star-lamp.jpg',
      'https://cdn.example.com/share-card.jpg',
      'https://cdn.example.com/payment-guide.jpg',
    ]);
  });

  it('colspan=55 的合法宽表不被钳到 50 列而错位', () => {
    const html = `<!doctype html><html><body><table>
      <thead><tr><th colspan="55">宽表头</th><th>尾列</th></tr></thead>
      <tbody><tr><td colspan="55">宽数据</td><td>尾值</td></tr></tbody>
    </table></body></html>`;
    const parsed = parseTableDom(parseDoc(html).querySelector('table') as HTMLTableElement);
    expect(parsed).not.toBeNull();
    if (!parsed) return;
    expect(parsed.columns).toBe(56);
    expect(parsed.headerCells[0]?.colspan).toBe(55);
    expect(parsed.headerLabels[54]).toBe('宽表头');
    expect(parsed.headerLabels[55]).toBe('尾列');
    expect(parsed.rows[0]?.cells).toHaveLength(56);
    expect(parsed.rows[0]?.cells[54]).toBe('宽数据');
    expect(parsed.rows[0]?.cells[55]).toBe('尾值');
  });
});
