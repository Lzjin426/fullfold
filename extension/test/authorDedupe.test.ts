// @vitest-environment jsdom
/**
 * 作者规范化去重回归（arXiv / Nature 真站重复作者）：
 * - JSON-LD 全名与 citation_author 的 `Last, First` 视为同一人，保留首次出现的更完整写法；
 * - 只有确实不同的作者（如中间名首字母不同）才分别保留。
 */
import { describe, expect, it } from 'vitest';
import { extractArticleFromHtml } from '../src/lib/article';

function page(head: string, body: string): string {
  return `<!doctype html><html lang="en"><head><meta charset="utf-8">${head}</head><body>${body}</body></html>`;
}

const AUTHOR_BODY = `
<main><article>
  <h1>Example scholarly article</h1>
  <p>This is a synthetic scholarly article body long enough for Defuddle to extract cleanly.</p>
  <p>Second paragraph continues the abstract with reproducible details and conclusions.</p>
</article></main>`;

describe('作者规范化去重：Last, First ↔ First Last / 音调 / 标点', () => {
  it('JSON-LD 全名与 meta citation_author 倒序形式合并，保留全名顺序且不合并不同中间名作者', async () => {
    const ld = JSON.stringify({
      '@context': 'https://schema.org',
      '@type': 'ScholarlyArticle',
      headline: 'Example scholarly article',
      author: [
        { '@type': 'Person', name: 'John A. Smith' },
        { '@type': 'Person', name: 'Maria García' },
        { '@type': 'Person', name: 'John B. Smith' },
        { '@type': 'Person', name: 'Émile Zola' },
      ],
      datePublished: '2026-12-01',
    });
    const head = `
      <title>Example scholarly article - Example Journal</title>
      <script type="application/ld+json">${ld}</script>
      <meta name="citation_author" content="Smith, John A.">
      <meta name="citation_author" content="Garcia, Maria">
      <meta name="citation_author" content="Zola, Émile">
      <meta name="citation_author" content="Smith, John B.">`;
    const result = await extractArticleFromHtml(
      'https://journal.example.com/articles/1',
      'Example scholarly article - Example Journal',
      page(head, AUTHOR_BODY),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(result.article.author).toBe('John A. Smith、Maria García、John B. Smith、Émile Zola');
    expect(md).toContain('作者：John A. Smith、Maria García、John B. Smith、Émile Zola');
    expect(md).not.toContain('Smith, John A.');
    expect(md).not.toContain('Garcia, Maria');
    expect(md).not.toContain('Zola, Émile');
    expect(md).not.toContain('Smith, John B.');
    expect(md.match(/John [AB]\. Smith/g)?.length).toBe(2);
  });

  it('and / 分号组成的 meta 作者串按同人归并，不追加倒序重复条目', async () => {
    const ld = JSON.stringify({
      '@context': 'https://schema.org',
      '@type': 'Article',
      headline: 'Example news article',
      author: [
        { '@type': 'Person', name: 'Alice Smith' },
        { '@type': 'Person', name: 'Bob Jones' },
      ],
    });
    const head = `
      <title>Example news article - Example News</title>
      <script type="application/ld+json">${ld}</script>
      <meta name="author" content="Alice Smith and Bob Jones">
      <meta name="citation_author" content="Smith, Alice; Jones, Bob">`;
    const result = await extractArticleFromHtml(
      'https://news.example.com/articles/2',
      'Example news article - Example News',
      page(head, AUTHOR_BODY),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const md = result.article.markdown;
    expect(md).toContain('作者：Alice Smith、Bob Jones');
    expect(md).not.toContain('Smith, Alice; Jones, Bob');
    expect(md).not.toContain('Alice Smith and Bob Jones');
    expect(md.match(/Alice Smith/g)?.length).toBe(1);
    expect(md.match(/Bob Jones/g)?.length).toBe(1);
  });
});
