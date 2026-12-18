// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  extractClipTemplate,
  MAX_SELECTION_MODELS,
  MAX_SELECTION_ROWS,
  MAX_TABLE_COLUMNS,
  MAX_TABLE_ROWS,
  MAX_TEMPLATE_FIELDS,
  MAX_TEMPLATE_FOOTNOTES,
  MAX_TEMPLATE_IMAGES,
  MAX_TEMPLATE_PROVENANCE,
} from '../src/lib/templates';

function parseDoc(html: string): Document {
  return new DOMParser().parseFromString(html, 'text/html');
}

function productHtml(imageUrls: string[], extraBody = ''): string {
  return `<!doctype html><html><head><title>临界商品</title>
    <meta property="og:type" content="product">
    <script type="application/ld+json">${JSON.stringify({
      '@type': 'Product',
      name: '临界商品',
      image: imageUrls,
      offers: { '@type': 'Offer', price: '20.00', priceCurrency: 'USD' },
    })}</script>
  </head><body><main><article class="product-detail">
    <h1>临界商品</h1>
    <div class="product-price">$20.00 USD</div>
    ${extraBody}
    <form action="/cart/add"><button type="submit">Add to cart</button></form>
  </article></main></body></html>`;
}

function selectionModelsHtml(modelCount: number): string {
  const models = Array.from({ length: modelCount }, (_, i) => `M${i + 1}`);
  const header = `<tr><th>参数</th>${models.map((name) => `<th>${name}</th>`).join('')}</tr>`;
  const body = [0, 1]
    .map(
      (r) =>
        `<tr><td>参数 ${r}</td>${models
          .map((_, i) => `<td>${r + i}</td>`)
          .join('')}</tr>`,
    )
    .join('');
  return `<!doctype html><html><head><title>R 系列减速机参数对比</title></head><body><article>
    <h1>R 系列减速机参数对比</h1>
    <table><thead>${header}</thead><tbody>${body}</tbody></table>
  </article></body></html>`;
}

function selectionRowsHtml(rowCount: number): string {
  const rows = Array.from(
    { length: rowCount },
    (_, i) => `<tr><td>参数 ${i}</td><td>${i}</td><td>${i + 1}</td></tr>`,
  ).join('');
  return `<!doctype html><html><head><title>R 系列减速机参数对比</title></head><body><article>
    <h1>R 系列减速机参数对比</h1>
    <table>
      <thead><tr><th>参数</th><th>R63</th><th>R80</th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
  </article></body></html>`;
}

function selectionProvenanceHtml(noteCount: number, duplicate = false): string {
  const notes = Array.from({ length: noteCount }, (_, i) => `出处 ${i}`);
  if (duplicate) notes[notes.length - 1] = notes[0]!;
  const foot = `<tfoot>${notes.map((note) => `<tr><td>${note}</td></tr>`).join('')}</tfoot>`;
  return `<!doctype html><html><head><title>R 系列减速机参数对比</title></head><body><article>
    <h1>R 系列减速机参数对比</h1>
    <table>
      <thead><tr><th>参数</th><th>R63</th><th>R80</th></tr></thead>
      <tbody>
        <tr><td>参数 A</td><td>1</td><td>2</td></tr>
        <tr><td>参数 B</td><td>3</td><td>4</td></tr>
      </tbody>
      ${foot}
    </table>
  </article></body></html>`;
}

function tableRowsHtml(rowCount: number): string {
  const rows = Array.from({ length: rowCount }, (_, i) => {
    const first =
      i === 0
        ? '<td><input type="checkbox" checked> R0</td>'
        : `<td>R${i}</td>`;
    return `<tr>${first}<td>${i}</td><td>${i}</td></tr>`;
  }).join('');
  return `<!doctype html><html><head><title>负载报告</title></head><body><article>
    <h1>负载报告</h1>
    <table>
      <thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
  </article></body></html>`;
}

function tableColumnsHtml(columnCount: number): string {
  const headers = Array.from({ length: columnCount }, (_, i) => `<th>列${i}</th>`).join('');
  const cells = Array.from(
    { length: columnCount - 1 },
    (_, i) => `<td>值${i}</td>`,
  ).join('');
  return `<!doctype html><html><head><title>宽表报告</title></head><body><article>
    <h1>宽表报告</h1>
    <table>
      <thead><tr>${headers}</tr></thead>
      <tbody><tr><td><input type="checkbox" checked> R0</td>${cells}</tr></tbody>
    </table>
  </article></body></html>`;
}

function tableFootnotesHtml(noteCount: number, duplicate = false): string {
  const notes = Array.from({ length: noteCount }, (_, i) => `脚注 ${i}`);
  if (duplicate) notes[notes.length - 1] = notes[0]!;
  return `<!doctype html><html><head><title>报告</title></head><body><article>
    <h1>报告</h1>
    <table>
      <thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead>
      <tbody><tr><td><input type="checkbox" checked> A</td><td>1</td><td>2</td></tr></tbody>
      <tfoot>${notes.map((note) => `<tr><td>${note}</td></tr>`).join('')}</tfoot>
    </table>
  </article></body></html>`;
}

describe('模板业务数量限制临界值与超限 1 项', () => {
  it('商品属性 64 项通过、65 个不同项回退；重复项先去重', () => {
    const fields = (count: number) =>
      Array.from(
        { length: count },
        (_, i) => `<dt>参数 ${i}</dt><dd>值 ${i}</dd>`,
      ).join('');
    const atLimit = extractClipTemplate(
      parseDoc(productHtml(['https://cdn.example.com/a.jpg'], `<dl>${fields(MAX_TEMPLATE_FIELDS)}</dl>`)),
      'https://shop.example.com/attrs',
    );
    expect(atLimit?.kind).toBe('product');
    if (atLimit?.kind === 'product') {
      expect(atLimit.attributes).toHaveLength(MAX_TEMPLATE_FIELDS);
    }
    const dedup = extractClipTemplate(
      parseDoc(
        productHtml(
          ['https://cdn.example.com/a.jpg'],
          `<dl>${fields(MAX_TEMPLATE_FIELDS)}<dt>参数 0</dt><dd>重复项</dd></dl>`,
        ),
      ),
      'https://shop.example.com/attrs-dup',
    );
    expect(dedup?.kind).toBe('product');
    if (dedup?.kind === 'product') {
      expect(dedup.attributes).toHaveLength(MAX_TEMPLATE_FIELDS);
    }
    const over = extractClipTemplate(
      parseDoc(
        productHtml(
          ['https://cdn.example.com/a.jpg'],
          `<dl>${fields(MAX_TEMPLATE_FIELDS + 1)}</dl>`,
        ),
      ),
      'https://shop.example.com/attrs-over',
    );
    expect(over).toBeNull();
  });

  it('商品选中款式 64 项通过、65 项回退；重复款式先去重', () => {
    const selects = (count: number) =>
      Array.from(
        { length: count },
        (_, i) =>
          `<label for="v${i}">款式 ${i}</label><select id="v${i}" name="style${i}"><option selected value="v${i}">值 ${i}</option></select>`,
      ).join('');
    const atLimit = extractClipTemplate(
      parseDoc(productHtml(['https://cdn.example.com/a.jpg'], selects(MAX_TEMPLATE_FIELDS))),
      'https://shop.example.com/variants',
    );
    expect(atLimit?.kind).toBe('product');
    if (atLimit?.kind === 'product') {
      expect(atLimit.selected_variant).toHaveLength(MAX_TEMPLATE_FIELDS);
    }
    const dedup = extractClipTemplate(
      parseDoc(
        productHtml(
          ['https://cdn.example.com/a.jpg'],
          `${selects(MAX_TEMPLATE_FIELDS)}<label for="v0">款式 0</label><select id="v0" name="dup"><option selected value="v0">值 0</option></select>`,
        ),
      ),
      'https://shop.example.com/variants-dup',
    );
    expect(dedup?.kind).toBe('product');
    if (dedup?.kind === 'product') {
      expect(dedup.selected_variant).toHaveLength(MAX_TEMPLATE_FIELDS);
    }
    const over = extractClipTemplate(
      parseDoc(productHtml(['https://cdn.example.com/a.jpg'], selects(MAX_TEMPLATE_FIELDS + 1))),
      'https://shop.example.com/variants-over',
    );
    expect(over).toBeNull();
  });

  it('商品图片 16 张通过、17 张回退', () => {
    const urls = (count: number) =>
      Array.from({ length: count }, (_, i) => `https://cdn.example.com/p${i}.jpg`);
    const atLimit = extractClipTemplate(
      parseDoc(productHtml(urls(MAX_TEMPLATE_IMAGES))),
      'https://shop.example.com/images-16',
    );
    expect(atLimit?.kind).toBe('product');
    if (atLimit?.kind === 'product') {
      expect(atLimit.images).toHaveLength(MAX_TEMPLATE_IMAGES);
    }
    expect(
      extractClipTemplate(
        parseDoc(productHtml(urls(MAX_TEMPLATE_IMAGES + 1))),
        'https://shop.example.com/images-17',
      ),
    ).toBeNull();
  });

  it('选型型号 500 个通过、501 个回退', () => {
    const atLimit = extractClipTemplate(
      parseDoc(selectionModelsHtml(MAX_SELECTION_MODELS)),
      'https://specs.example.com/models',
    );
    expect(atLimit?.kind).toBe('selection');
    if (atLimit?.kind === 'selection') {
      expect(atLimit.models).toHaveLength(MAX_SELECTION_MODELS);
    }
    expect(
      extractClipTemplate(
        parseDoc(selectionModelsHtml(MAX_SELECTION_MODELS + 1)),
        'https://specs.example.com/models-over',
      ),
    ).toBeNull();
  });

  it('选型参数行 300 行通过、301 行回退', () => {
    const atLimit = extractClipTemplate(
      parseDoc(selectionRowsHtml(MAX_SELECTION_ROWS)),
      'https://specs.example.com/rows',
    );
    expect(atLimit?.kind).toBe('selection');
    if (atLimit?.kind === 'selection') {
      expect(atLimit.rows).toHaveLength(MAX_SELECTION_ROWS);
    }
    expect(
      extractClipTemplate(
        parseDoc(selectionRowsHtml(MAX_SELECTION_ROWS + 1)),
        'https://specs.example.com/rows-over',
      ),
    ).toBeNull();
  });

  it('选型出处 12 条通过、13 条回退；重复出处先去重', () => {
    const atLimit = extractClipTemplate(
      parseDoc(selectionProvenanceHtml(MAX_TEMPLATE_PROVENANCE)),
      'https://specs.example.com/prov',
    );
    expect(atLimit?.kind).toBe('selection');
    if (atLimit?.kind === 'selection') {
      expect(atLimit.provenance).toHaveLength(MAX_TEMPLATE_PROVENANCE);
    }
    const dedup = extractClipTemplate(
      parseDoc(selectionProvenanceHtml(MAX_TEMPLATE_PROVENANCE + 1, true)),
      'https://specs.example.com/prov-dup',
    );
    expect(dedup?.kind).toBe('selection');
    if (dedup?.kind === 'selection') {
      expect(dedup.provenance).toHaveLength(MAX_TEMPLATE_PROVENANCE);
    }
    expect(
      extractClipTemplate(
        parseDoc(selectionProvenanceHtml(MAX_TEMPLATE_PROVENANCE + 1)),
        'https://specs.example.com/prov-over',
      ),
    ).toBeNull();
  });

  it('表格 1000 行通过、1001 行回退', () => {
    const atLimit = extractClipTemplate(
      parseDoc(tableRowsHtml(MAX_TABLE_ROWS)),
      'https://lab.example.com/rows',
    );
    expect(atLimit?.kind).toBe('table');
    if (atLimit?.kind === 'table') {
      expect(atLimit.rows).toHaveLength(MAX_TABLE_ROWS);
    }
    expect(
      extractClipTemplate(
        parseDoc(tableRowsHtml(MAX_TABLE_ROWS + 1)),
        'https://lab.example.com/rows-over',
      ),
    ).toBeNull();
  });

  it('表格 64 列通过、65 列回退', () => {
    const atLimit = extractClipTemplate(
      parseDoc(tableColumnsHtml(MAX_TABLE_COLUMNS)),
      'https://lab.example.com/cols',
    );
    expect(atLimit?.kind).toBe('table');
    if (atLimit?.kind === 'table') {
      expect(atLimit.columns).toBe(MAX_TABLE_COLUMNS);
    }
    expect(
      extractClipTemplate(
        parseDoc(tableColumnsHtml(MAX_TABLE_COLUMNS + 1)),
        'https://lab.example.com/cols-over',
      ),
    ).toBeNull();
  });

  it('表格脚注 20 条通过、21 条回退；重复脚注先去重', () => {
    const atLimit = extractClipTemplate(
      parseDoc(tableFootnotesHtml(MAX_TEMPLATE_FOOTNOTES)),
      'https://lab.example.com/notes',
    );
    expect(atLimit?.kind).toBe('table');
    if (atLimit?.kind === 'table') {
      expect(atLimit.footnotes).toHaveLength(MAX_TEMPLATE_FOOTNOTES);
    }
    const dedup = extractClipTemplate(
      parseDoc(tableFootnotesHtml(MAX_TEMPLATE_FOOTNOTES + 1, true)),
      'https://lab.example.com/notes-dup',
    );
    expect(dedup?.kind).toBe('table');
    if (dedup?.kind === 'table') {
      expect(dedup.footnotes).toHaveLength(MAX_TEMPLATE_FOOTNOTES);
    }
    expect(
      extractClipTemplate(
        parseDoc(tableFootnotesHtml(MAX_TEMPLATE_FOOTNOTES + 1)),
        'https://lab.example.com/notes-over',
      ),
    ).toBeNull();
  });

  it('明确的上下文取样保留最近 4 块，不算超限；顺序保持原文档顺序', () => {
    const paragraphs = Array.from({ length: 8 }, (_, i) => `<p>上下文 ${i}</p>`).join('');
    const html = `<!doctype html><html><head><title>取样报告</title></head><body><article>
      <h1>取样报告</h1>
      <section>
        ${paragraphs}
        <table>
          <thead><tr><th rowspan="2">组</th><th colspan="2">温度</th></tr><tr><th>输入</th><th>输出</th></tr></thead>
          <tbody><tr><td>A</td><td>1</td><td>2</td></tr></tbody>
        </table>
      </section>
    </article></body></html>`;
    const template = extractClipTemplate(parseDoc(html), 'https://lab.example.com/sample-context');
    expect(template?.kind).toBe('table');
    if (template?.kind !== 'table') return;
    expect(template.context_before).toEqual(['上下文 4', '上下文 5', '上下文 6', '上下文 7']);
  });
});
