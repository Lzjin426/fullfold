// @vitest-environment jsdom
/**
 * GitHub README 图片元信息回归：
 * - 徽章保持同一行内关系与原链接，width/height/style 尺寸不丢失；
 * - 正文大图保留 width/height 属性；
 * - 深/浅色 <picture><source> 不会在离线快照里残留远端 srcset。
 */
import { describe, expect, it } from 'vitest';
import { parseGithubRepoContent } from '../src/lib/sites/github';

const REPO_URL = 'https://github.com/alice/fullfold-demo';
const IMAGE_META_MARK = '\uE001';

interface MetaPayload {
  alt: string;
  w?: number;
  h?: number;
  wp?: number;
  hp?: number;
  l?: number;
}

function decodeMeta(alt: string): MetaPayload | null {
  if (!alt.startsWith(IMAGE_META_MARK)) return null;
  const hex = alt.slice(1);
  const bytes = new Uint8Array(hex.match(/../g)!.map((part) => Number.parseInt(part, 16)));
  return JSON.parse(new TextDecoder().decode(bytes)) as MetaPayload;
}

function readmeFrom(html: string) {
  const doc = new DOMParser().parseFromString(
    `<!doctype html><html><head><base href="${REPO_URL}"></head><body>
      <article class="markdown-body entry-content">${html}</article>
    </body></html>`,
    'text/html',
  );
  const content = parseGithubRepoContent(doc, REPO_URL);
  if (!content?.readme) throw new Error('missing readme');
  return content.readme;
}

describe('GitHub README 图片与徽章信息', () => {
  it('同一段徽章保留原链接、尺寸与行内排列，正文大图保留 width/height', () => {
    const readme = readmeFrom(`
      <p align="center">
        <a href="https://example.com/docs"><img src="https://img.shields.io/badge/Docs-green.svg" alt="Docs" style="height: 7em"></a>
        <a href="https://arxiv.org/abs/2405.15793"><img src="https://img.shields.io/badge/arxiv-red.svg" alt="arxiv" width="120" height="28"></a>
      </p>
      <p><a href="https://example.com/ci"><img src="https://example.com/ci.svg" alt="CI"></a></p>
      <p><img src="https://example.com/logo.png" alt="Logo" width="400"></p>
    `);
    const lines = readme.markdown.split('\n');
    const badgeLine = lines.find((line) => line.includes('Docs')) ?? '';
    expect(badgeLine).toContain('[![');
    expect(badgeLine).toContain('](https://example.com/docs)');
    expect(badgeLine).toContain('](https://arxiv.org/abs/2405.15793)');
    expect(badgeLine).toContain('[![');
    // 两个徽章在同一行内，未拆成独立段落。
    expect(badgeLine.match(/\]\(https:\/\/(?:example\.com\/docs|arxiv\.org\/abs\/2405\.15793)\)/g)).toHaveLength(2);

    const docsAlt = badgeLine.match(/!\[([^\]]+)\]\(https:\/\/img\.shields\.io\/badge\/Docs-green\.svg\)/)?.[1] ?? '';
    expect(decodeMeta(docsAlt)).toEqual({ alt: 'Docs', h: 112, l: 1 });
    const arxivAlt =
      badgeLine.match(/!\[([^\]]+)\]\(https:\/\/img\.shields\.io\/badge\/arxiv-red\.svg\)/)?.[1] ?? '';
    expect(decodeMeta(arxivAlt)).toEqual({ alt: 'arxiv', w: 120, h: 28, l: 1 });

    const ciLine = lines.find((line) => line.includes('ci.svg')) ?? '';
    const ciAlt = ciLine.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/ci\.svg\)/)?.[1] ?? '';
    expect(decodeMeta(ciAlt)).toEqual({ alt: 'CI', l: 1 });

    const logoLine = lines.find((line) => line.includes('logo.png')) ?? '';
    const logoAlt = logoLine.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/logo\.png\)/)?.[1] ?? '';
    expect(decodeMeta(logoAlt)).toEqual({ alt: 'Logo', w: 400 });
    expect(readme.images).toEqual([
      'https://img.shields.io/badge/Docs-green.svg',
      'https://img.shields.io/badge/arxiv-red.svg',
      'https://example.com/ci.svg',
      'https://example.com/logo.png',
    ]);
  });

  it('百分比宽度与 style 尺寸进入载体，picture 的远端 source 不残留在离线快照', () => {
    const readme = readmeFrom(`
      <p align="center">
        <img src="https://example.com/gif-a.gif" alt="a" width="52%">
        <img src="https://example.com/gif-b.gif" alt="b" style="width: 150px">
      </p>
      <p align="center">
        <picture>
          <source media="(prefers-color-scheme: dark)" srcset="https://example.com/logo-dark.png">
          <source media="(prefers-color-scheme: light)" srcset="https://example.com/logo-light.png">
          <img alt="nerfstudio" src="https://example.com/logo-light.png" width="400">
        </picture>
      </p>
    `);
    const gifAAlt = readme.markdown.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/gif-a\.gif\)/)?.[1] ?? '';
    expect(decodeMeta(gifAAlt)).toEqual({ alt: 'a', wp: 52 });
    const gifBAlt = readme.markdown.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/gif-b\.gif\)/)?.[1] ?? '';
    expect(decodeMeta(gifBAlt)).toEqual({ alt: 'b', w: 150 });
    const logoAlt = readme.markdown.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/logo-light\.png\)/)?.[1] ?? '';
    expect(decodeMeta(logoAlt)).toEqual({ alt: 'nerfstudio', w: 400 });

    expect(readme.html).not.toContain('<source');
    expect(readme.html).not.toContain('logo-dark.png');
    expect(readme.html).toContain('src="https://example.com/logo-light.png"');
    expect(readme.html).toContain('width="400"');
  });

  it('动画图包装器取外层百分比宽度，隐藏的播放器副本不重复进正文', () => {
    const readme = readmeFrom(`
      <p><animated-image style="width: 52%;"><a href="https://example.com/a.gif"><img src="https://example.com/a.gif" style="max-width: 100%;"></a>
        <span class="AnimatedImagePlayer" hidden><a href="https://example.com/a.gif"><img src="https://example.com/a.gif" alt="a.gif"></a></span>
      </animated-image></p>
    `);
    expect(readme.markdown.match(/a\.gif/g)).toHaveLength(2);
    const alt = readme.markdown.match(/!\[([^\]]+)\]\(https:\/\/example\.com\/a\.gif\)/)?.[1] ?? '';
    expect(decodeMeta(alt)).toEqual({ alt: '', wp: 52, l: 1 });
    expect(readme.markdown).not.toContain('a.gif](');
  });

  it('无尺寸且无链接的普通图片保持纯 alt，不额外改写文案', () => {
    const readme = readmeFrom(
      '<p><img src="https://example.com/plain.png" alt="普通插图"></p>',
    );
    expect(readme.markdown).toContain('![普通插图](https://example.com/plain.png)');
    expect(readme.markdown).not.toContain(IMAGE_META_MARK);
  });
});
