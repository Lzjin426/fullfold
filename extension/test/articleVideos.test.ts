// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest';
import { extractArticleFromHtml, extractArticleFromLiveDocument, VIDEO_PLACEHOLDER_TEXT } from '../src/lib/article';
import {
  ARTICLE_VIDEO_MIN_PROTOCOL,
  articleFullySaved,
  articleResultDetail,
  articleResultMessage,
  articleVideosEnabled,
  captureArticleWithVideos,
  captureReportCounts,
  captureReportMessage,
  planArticleVideos,
  type ArticleFlowDeps,
  type ArticleSaveSummary,
  type SentArticle,
} from '../src/lib/articleVideos';
import { createDiagLogger, type DiagEntry, type DiagSink } from '../src/lib/diagLog';
import { clampVideoMeta, mergeVideoCandidates, type MergeResult } from '../src/lib/video';
import type { CaptureReport } from '../src/lib/types';

const PAGE_URL = 'https://example.com/posts/video';

const LONG_PARAGRAPH =
  '这是一段足够长的正文，用于让 Defuddle 认为页面是一篇真正的文章。正文继续延长，确保内容分数足够高，不会被判定为空页面或导航区域。';

const VIDEO_HTML = `<!doctype html>
<html>
<head><title>视频文章</title></head>
<body>
  <nav>站点导航</nav>
  <article>
    <h1>视频文章</h1>
    <p>开头：${LONG_PARAGRAPH}</p>
    <div class="player"><video src="https://cdn.example.com/media/first.mp4" controls></video></div>
    <p>中间：${LONG_PARAGRAPH}</p>
    <figure><video controls><source src="/media/second.mp4" type="video/mp4"></video></figure>
    <p>结尾：${LONG_PARAGRAPH}</p>
  </article>
  <footer>版权信息</footer>
</body>
</html>`;

function memoryLogger(): { logger: ReturnType<typeof createDiagLogger>; entries: DiagEntry[] } {
  const entries: DiagEntry[] = [];
  const sink: DiagSink = {
    write: async (entry) => {
      entries.push(entry);
    },
  };
  const quiet = { info: () => {}, warn: () => {}, error: () => {} };
  return { logger: createDiagLogger(sink, quiet), entries };
}

function merged(scanned: string[], sniffed: string[] = []): MergeResult {
  return mergeVideoCandidates(
    sniffed.map((url, i) => ({ url, type: 'media', at: i })),
    [
      {
        frameId: 0,
        frameUrl: PAGE_URL,
        videos: scanned.map((url) => ({ url, poster: '', duration: 0, width: 0, height: 0 })),
      },
    ],
  );
}

function countMarkdownPlaceholders(markdown: string): number {
  return markdown.split('\n').filter((line) => line === `[${VIDEO_PLACEHOLDER_TEXT}](${PAGE_URL})`).length;
}

function countHtmlPlaceholders(html: string): number {
  return html.split(`>${VIDEO_PLACEHOLDER_TEXT}</a>`).length - 1;
}

describe('视频占位注入', () => {
  it('占位穿过 Defuddle，按正文顺序独占一行，并记录每个位置的视频地址', async () => {
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', VIDEO_HTML, { videoPlaceholders: true });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { markdown, html, text, videoSlots } = result.article;

    const placeholderLine = `[${VIDEO_PLACEHOLDER_TEXT}](${PAGE_URL})`;
    const lines = markdown.split('\n');
    const placeholderIndexes = lines.flatMap((line, i) => (line === placeholderLine ? [i] : []));
    expect(placeholderIndexes).toHaveLength(2);
    const openingAt = lines.findIndex((line) => line.includes('开头：'));
    const middleAt = lines.findIndex((line) => line.includes('中间：'));
    const endingAt = lines.findIndex((line) => line.includes('结尾：'));
    expect(openingAt).toBeLessThan(placeholderIndexes[0]);
    expect(placeholderIndexes[0]).toBeLessThan(middleAt);
    expect(middleAt).toBeLessThan(placeholderIndexes[1]);
    expect(placeholderIndexes[1]).toBeLessThan(endingAt);

    expect(videoSlots).toEqual([
      { src: 'https://cdn.example.com/media/first.mp4' },
      { src: 'https://example.com/media/second.mp4' },
    ]);
    expect(markdown).not.toContain('FULLFOLDVIDEO');
    expect(html).not.toContain('FULLFOLDVIDEO');
    expect(text).not.toContain('FULLFOLDVIDEO');
    expect(html).toContain(`>${VIDEO_PLACEHOLDER_TEXT}</a>`);
    expect(html).not.toContain('<video');
  });

  it('页面原文含旧格式标记文字时不会被当成占位，md 与 html 占位数一致', async () => {
    const forged = VIDEO_HTML.replace(
      '<p>开头：',
      `<p>伪造：FULLFOLDVIDEOSLOT0END 与 FULLFOLDVIDEOSLOT7END ${LONG_PARAGRAPH}</p>\n    <p>开头：`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', forged, { videoPlaceholders: true });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { markdown, html, videoSlots } = result.article;
    expect(videoSlots).toEqual([
      { src: 'https://cdn.example.com/media/first.mp4' },
      { src: 'https://example.com/media/second.mp4' },
    ]);
    expect(countMarkdownPlaceholders(markdown)).toBe(2);
    expect(countHtmlPlaceholders(html)).toBe(2);
  });

  it('即使页面猜中了 nonce，HTML 也只替换 Markdown 接受过的标记，两边计数一致', async () => {
    const nonce = 'TESTNONCE';
    const forged = VIDEO_HTML.replace(
      '<p>开头：',
      `<p>伪造：FULLFOLDVIDEO${nonce}SLOT0END 与 FULLFOLDVIDEO${nonce}SLOT7END ${LONG_PARAGRAPH}</p>\n    <p>开头：`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', forged, {
      videoPlaceholders: true,
      videoMarkerNonce: nonce,
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { markdown, html, text, videoSlots } = result.article;
    expect(videoSlots).toHaveLength(2);
    expect(countMarkdownPlaceholders(markdown)).toBe(2);
    expect(countHtmlPlaceholders(html)).toBe(2);
    expect(markdown).not.toContain('FULLFOLDVIDEO');
    expect(html).not.toContain('FULLFOLDVIDEO');
    expect(text).not.toContain('FULLFOLDVIDEO');
  });

  it('活页面提取：只有开启时才插占位，不改动真实页面', () => {
    document.open();
    document.write(VIDEO_HTML);
    document.close();

    const plain = extractArticleFromLiveDocument(document, window);
    expect(plain.ok).toBe(true);
    if (!plain.ok) return;
    expect(plain.article.markdown).not.toContain(VIDEO_PLACEHOLDER_TEXT);
    expect(plain.article.videoSlots).toBeUndefined();

    const withVideos = extractArticleFromLiveDocument(document, window, { videoPlaceholders: true });
    expect(withVideos.ok).toBe(true);
    if (!withVideos.ok) return;
    expect(withVideos.article.videoSlots).toHaveLength(2);
    expect(withVideos.article.markdown.split('\n').filter((line) => line.startsWith(`[${VIDEO_PLACEHOLDER_TEXT}](`)))
      .toHaveLength(2);
    expect(document.querySelectorAll('video')).toHaveLength(2);
  });
});

function articleWith(middle: string): string {
  return `<!doctype html>
<html>
<head><title>视频文章</title></head>
<body>
  <article>
    <h1>视频文章</h1>
    <p>开头：${LONG_PARAGRAPH}</p>
    ${middle}
    <p>结尾：${LONG_PARAGRAPH}</p>
  </article>
</body>
</html>`;
}

function expectConsistentPlaceholders(
  article: { markdown: string; html: string; text: string; videoSlots?: unknown[] },
  count: number,
): void {
  expect(article.videoSlots).toHaveLength(count);
  expect(countMarkdownPlaceholders(article.markdown)).toBe(count);
  expect(countHtmlPlaceholders(article.html)).toBe(count);
  expect(article.text.split(VIDEO_PLACEHOLDER_TEXT).length - 1).toBe(count);
  expect(article.markdown).not.toContain('FULLFOLDVIDEO');
  expect(article.html).not.toContain('FULLFOLDVIDEO');
  expect(article.text).not.toContain('FULLFOLDVIDEO');
}

describe('视频占位与代码块', () => {
  it('代码块内容含 ~~~ 行时，后面的视频仍能变成占位', async () => {
    const page = articleWith(
      `<pre><code>line\n~~~\nmore</code></pre>
    <p>中间：${LONG_PARAGRAPH}</p>
    <video src="https://cdn.example.com/a.mp4"></video>`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', page, {
      videoPlaceholders: true,
      videoMarkerNonce: 'N1',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.article.markdown).toContain('~~~');
    expectConsistentPlaceholders(result.article, 1);
  });

  it('长围栏包着单独的 ``` 行时，后面的视频仍能变成占位', async () => {
    const page = articleWith(
      `<pre><code>\`\`\`\nonly one fence line</code></pre>
    <p>中间：${LONG_PARAGRAPH}</p>
    <video src="https://cdn.example.com/a.mp4"></video>`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', page, {
      videoPlaceholders: true,
      videoMarkerNonce: 'N1',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expectConsistentPlaceholders(result.article, 1);
  });
});

describe('被 <a> 包着的视频', () => {
  it('HTML 不产生嵌套 <a>，md 不产生嵌套链接，两侧占位数一致', async () => {
    const page = articleWith(
      `<p><a href="https://x.com/w"><video src="https://cdn.example.com/v1.mp4"></video></a></p>
    <p>中间：${LONG_PARAGRAPH}</p>
    <video src="https://cdn.example.com/v2.mp4"></video>`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', page, {
      videoPlaceholders: true,
      videoMarkerNonce: 'N1',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { markdown, html, videoSlots } = result.article;
    expectConsistentPlaceholders(result.article, 2);
    expect(videoSlots).toEqual([{ src: 'https://cdn.example.com/v1.mp4' }, { src: 'https://cdn.example.com/v2.mp4' }]);
    expect(markdown).not.toContain('[[');
    const parsed = new DOMParser().parseFromString(html, 'text/html');
    expect(parsed.querySelectorAll('a a')).toHaveLength(0);
    expect(html).not.toMatch(/<a\b[^>]*>(?:(?!<\/a>)[\s\S])*<a\b/i);
  });

  it('链接里视频前后还有文字时，占位落在两段文字之间', async () => {
    const page = articleWith(
      `<p>前 <a href="https://x.com/w">文字<video src="https://cdn.example.com/v1.mp4"></video>后字</a> 尾</p>
    <p>中间：${LONG_PARAGRAPH}</p>
    <video src="https://cdn.example.com/v2.mp4"></video>`,
    );
    const result = await extractArticleFromHtml(PAGE_URL, '视频文章', page, {
      videoPlaceholders: true,
      videoMarkerNonce: 'N1',
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    const { html } = result.article;
    expectConsistentPlaceholders(result.article, 2);
    expect(html).not.toMatch(/<a\b[^>]*>(?:(?!<\/a>)[\s\S])*<a\b/i);
    const before = html.indexOf('文字');
    const placeholder = html.indexOf(`>${VIDEO_PLACEHOLDER_TEXT}</a>`);
    const after = html.indexOf('后字');
    expect(before).toBeLessThan(placeholder);
    expect(placeholder).toBeLessThan(after);
  });
});

describe('视频与占位的匹配', () => {
  it('有直链的视频精确匹配到自己的位置', () => {
    const slots = [{ src: 'https://cdn.example.com/a.mp4' }, { src: 'https://cdn.example.com/b.mp4#t=3' }];
    const plan = planArticleVideos(slots, merged(['https://cdn.example.com/b.mp4', 'https://cdn.example.com/a.mp4']));
    expect(plan.planned).toEqual([
      { videoUrl: 'https://cdn.example.com/a.mp4', slot: 0, name: 'a.mp4' },
      { videoUrl: 'https://cdn.example.com/b.mp4', slot: 1, name: 'b.mp4' },
    ]);
    expect(plan.skipped).toEqual([]);
  });

  it('blob: 视频按 DOM 顺序与嗅探地址配对，配不上的跳过', () => {
    const slots = [
      { src: 'blob:https://example.com/1' },
      { src: 'https://cdn.example.com/direct.mp4' },
      { src: 'blob:https://example.com/2' },
      { src: '' },
    ];
    const plan = planArticleVideos(
      slots,
      merged(['https://cdn.example.com/direct.mp4'], ['https://v.example.com/x.mp4?sig=1', 'https://v.example.com/y.mp4']),
    );
    expect(plan.planned).toEqual([
      { videoUrl: 'https://cdn.example.com/direct.mp4', slot: 1, name: 'direct.mp4' },
      { videoUrl: 'https://v.example.com/x.mp4?sig=1', slot: 0, name: 'x.mp4' },
      { videoUrl: 'https://v.example.com/y.mp4', slot: 2, name: 'y.mp4' },
    ]);
    expect(plan.skipped).toEqual([{ slot: 3, url: '', reason: 'blob_unmatched' }]);
  });

  it('blob: 视频只配嗅探地址，正文外的扫描直链不会占用 blob 位置', () => {
    const slots = [{ src: 'blob:https://example.com/1' }, { src: 'https://cdn.example.com/direct.mp4' }];
    const plan = planArticleVideos(
      slots,
      merged(
        ['https://cdn.example.com/direct.mp4', 'https://ads.example.com/sidebar.mp4'],
        ['https://v.example.com/x.mp4'],
      ),
    );
    expect(plan.planned).toEqual([
      { videoUrl: 'https://cdn.example.com/direct.mp4', slot: 1, name: 'direct.mp4' },
      { videoUrl: 'https://v.example.com/x.mp4', slot: 0, name: 'x.mp4' },
      { videoUrl: 'https://ads.example.com/sidebar.mp4', slot: null, name: 'sidebar.mp4' },
    ]);
    expect(plan.skipped).toEqual([]);
  });

  it('没有对应位置的视频用空 slot 追加；m3u8 一律跳过', () => {
    const slots = [{ src: 'https://cdn.example.com/live.m3u8' }];
    const plan = planArticleVideos(
      slots,
      merged(['https://cdn.example.com/live.m3u8', 'https://frame.example.com/inner.mp4'], ['https://v.example.com/other.m3u8']),
    );
    expect(plan.planned).toEqual([{ videoUrl: 'https://frame.example.com/inner.mp4', slot: null, name: 'inner.mp4' }]);
    expect(plan.skipped).toEqual([
      { slot: 0, url: 'https://cdn.example.com/live.m3u8', reason: 'hls' },
      { slot: null, url: 'https://v.example.com/other.m3u8', reason: 'hls' },
    ]);
  });

  it('视频名截断并去掉路径分隔符、换行、] 与 )', () => {
    const meta = clampVideoMeta({
      page_url: PAGE_URL,
      page_title: '',
      video_url: 'https://cdn.example.com/a.mp4',
      attach_to: 'cap_1',
      slot: 0,
      name: `a/b\\c]d)e\nf${'长'.repeat(500)}.mp4`,
    });
    expect(meta.name?.startsWith('abcde f')).toBe(true);
    expect(meta.name).not.toMatch(/[\\/\])\n]/);
    expect(Array.from(meta.name ?? '').length).toBeLessThanOrEqual(200);
    expect(meta.attach_to).toBe('cap_1');
    expect(meta.slot).toBe(0);
  });
});

describe('blob: 占位按页面位置配对', () => {
  const pageBlob = (n: number) => `blob:https://example.com/${n}`;
  const sniffedUrl = (n: number) => `https://v.example.com/${n}.mp4`;
  const threeOnPage = () => merged([pageBlob(1), pageBlob(2), pageBlob(3)], [sniffedUrl(1), sniffedUrl(2), sniffedUrl(3)]);

  it('选区占位是页面第 2 个 blob 视频、嗅探候选也是 3 个：配到第 2 个候选', () => {
    const plan = planArticleVideos([{ src: pageBlob(2) }], threeOnPage(), { appendUnplaced: false });
    expect(plan.planned).toEqual([{ videoUrl: sniffedUrl(2), slot: 0, name: '2.mp4' }]);
    expect(plan.skipped).toEqual([]);
  });

  it('选区模式下数量对不上就不猜：记为 blob_unmatched，不带任何视频', () => {
    const fewer = merged([pageBlob(1), pageBlob(2), pageBlob(3)], [sniffedUrl(1), sniffedUrl(2)]);
    const plan = planArticleVideos([{ src: pageBlob(2) }], fewer, { appendUnplaced: false });
    expect(plan.planned).toEqual([]);
    expect(plan.skipped).toEqual([{ slot: 0, url: pageBlob(2), reason: 'blob_unmatched' }]);
  });

  it('选区模式下占位地址不在页面列表里（或没有地址）同样不猜', () => {
    const plan = planArticleVideos([{ src: pageBlob(9) }, { src: '' }], threeOnPage(), { appendUnplaced: false });
    expect(plan.planned).toEqual([]);
    expect(plan.skipped.map((skip) => skip.reason)).toEqual(['blob_unmatched', 'blob_unmatched']);
  });

  it('整页模式数量对得上时也按位置配，剩下的追加到文末', () => {
    const plan = planArticleVideos([{ src: pageBlob(3) }, { src: '' }], threeOnPage());
    expect(plan.planned).toEqual([
      { videoUrl: sniffedUrl(3), slot: 0, name: '3.mp4' },
      { videoUrl: sniffedUrl(1), slot: 1, name: '1.mp4' },
      { videoUrl: sniffedUrl(2), slot: null, name: '2.mp4' },
    ]);
  });

  it('整页模式数量对不上时仍按顺序取', () => {
    const fewer = merged([pageBlob(1), pageBlob(2), pageBlob(3)], [sniffedUrl(1), sniffedUrl(2)]);
    const plan = planArticleVideos([{ src: pageBlob(2) }], fewer);
    expect(plan.planned[0]).toEqual({ videoUrl: sniffedUrl(1), slot: 0, name: '1.mp4' });
  });
});

describe('blob: 占位与 X 视频', () => {
  const xCandidate = (tweetId: string, blob: string) => ({
    url: `https://video.twimg.com/ext_tw_video/${tweetId}/pu/vid/1280x720/v.mp4`,
    poster: '',
    duration: 0,
    width: 1280,
    height: 720,
    sources: ['scan' as const],
    status: 'ok' as const,
    tweetId,
    blobSrcs: [blob],
  });
  const BLOB_1 = 'blob:https://x.com/1';
  const BLOB_2 = 'blob:https://x.com/2';
  const xMerged = (extra: MergeResult['candidates'] = []): MergeResult => ({
    candidates: [xCandidate('1', BLOB_1), xCandidate('2', BLOB_2), ...extra],
    blobs: [],
    hls: [],
    pageBlobs: [],
    xSpotBlobs: [BLOB_1, BLOB_2, 'blob:https://x.com/3'],
  });
  const sniffOnly = {
    url: 'https://cdn.example.com/ad.mp4',
    poster: '',
    duration: 0,
    width: 0,
    height: 0,
    sources: ['sniff' as const],
    status: 'ok' as const,
  };

  it('选区占位按 blob: 地址配到对应推文的候选（最高档），放回原位置', () => {
    const plan = planArticleVideos([{ src: BLOB_2 }], xMerged(), { appendUnplaced: false });
    expect(plan.planned).toEqual([{ videoUrl: xCandidate('2', BLOB_2).url, slot: 0, name: 'v.mp4' }]);
    expect(plan.skipped).toEqual([]);
  });

  it('配不上的 X 占位不去拿嗅探候选', () => {
    const selection = planArticleVideos([{ src: 'blob:https://x.com/3' }], xMerged([sniffOnly]), { appendUnplaced: false });
    expect(selection.planned).toEqual([]);
    expect(selection.skipped).toEqual([{ slot: 0, url: 'blob:https://x.com/3', reason: 'blob_unmatched' }]);
    const page = planArticleVideos([{ src: 'blob:https://x.com/3' }], xMerged([sniffOnly]));
    expect(page.planned.map((p) => p.slot)).toEqual([null, null, null]);
    expect(page.skipped).toEqual([{ slot: 0, url: 'blob:https://x.com/3', reason: 'blob_unmatched' }]);
  });
});

function report(items: string[], duplicates = 0): CaptureReport {
  return { accepted: items.length, duplicates, failed: [], items };
}

function sent(items: string[], duplicates = 0, imagesSent = 0): SentArticle {
  return { report: report(items, duplicates), imagesSent };
}

function selectionPage(videoSlots: Array<{ src: string }>) {
  return {
    url: PAGE_URL,
    title: '视频文章',
    extraction: {
      ok: true as const,
      article: {
        title: '视频文章',
        author: null,
        published_at: null,
        excerpt: null,
        site: 'example.com',
        cover: null,
        markdown: '正文',
        html: '<p>正文</p>',
        text: '正文',
        inlineImages: [],
        wordCount: 2,
        videoSlots,
      },
    },
  };
}

type FlowMocks = ArticleFlowDeps & {
  probeProtocol: ReturnType<typeof vi.fn>;
  extract: ReturnType<typeof vi.fn>;
  sendArticle: ReturnType<typeof vi.fn>;
  discover: ReturnType<typeof vi.fn>;
  prefetchVideos: ReturnType<typeof vi.fn>;
  commitVideos: ReturnType<typeof vi.fn>;
  discardVideos: ReturnType<typeof vi.fn>;
};

function flowDeps(overrides: Partial<ArticleFlowDeps> = {}): FlowMocks {
  const { logger } = memoryLogger();
  const deps = {
    probeProtocol: vi.fn(async () => 3),
    extract: vi.fn(async (videoPlaceholders: boolean) => ({
      url: PAGE_URL,
      title: '视频文章',
      extraction: {
        ok: true as const,
        article: {
          title: '视频文章',
          author: null,
          published_at: null,
          excerpt: null,
          site: 'example.com',
          cover: null,
          markdown: '正文',
          html: '<p>正文</p>',
          text: '正文',
          inlineImages: [],
          wordCount: 2,
          ...(videoPlaceholders ? { videoSlots: [{ src: 'https://cdn.example.com/a.mp4' }, { src: 'blob:x' }] } : {}),
        },
      },
    })),
    sendArticle: vi.fn(async () => sent(['cap_new'])),
    discover: vi.fn(async () => merged(['https://cdn.example.com/a.mp4'])),
    prefetchVideos: vi.fn(async (requests: unknown[]) => ({
      ok: true as const,
      jobIds: requests.map((_, i) => `j${i}`),
      skipped: 0,
    })),
    commitVideos: vi.fn(async (jobIds: string[]) => ({ ok: true as const, jobIds })),
    discardVideos: vi.fn(async () => {}),
    logger,
    ...overrides,
  };
  return deps as never;
}

describe('保存选中部分：只带选区内的视频', () => {
  const A = 'https://cdn.example.com/a.mp4';
  const OUTSIDE = 'https://cdn.example.com/outside.mp4';

  it('planArticleVideos：关掉追加后，没有占位的页面视频不进计划，也不算跳过', () => {
    const plan = planArticleVideos([{ src: A }], merged([A, OUTSIDE]), { appendUnplaced: false });
    expect(plan.planned).toEqual([{ videoUrl: A, slot: 0, name: 'a.mp4' }]);
    expect(plan.skipped).toEqual([]);
  });

  it('选区里有一个视频、页面上还有别的视频：只下载选区里的那个', async () => {
    const deps = flowDeps({
      appendUnplacedVideos: false,
      extract: vi.fn(async () => selectionPage([{ src: A }])),
      discover: vi.fn(async () => merged([A, OUTSIDE])),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    const requests = deps.prefetchVideos.mock.calls[0][0] as Array<{ videoUrl: string; slot: number | null }>;
    expect(requests.map((request) => [request.videoUrl, request.slot])).toEqual([[A, 0]]);
    expect(result.videos).toEqual({ articleExists: false, dispatched: 1, unsaved: 0 });
  });

  it('选区里没有视频：不查找、不下载页面视频，文章照存', async () => {
    const deps = flowDeps({
      appendUnplacedVideos: false,
      extract: vi.fn(async () => selectionPage([])),
      discover: vi.fn(async () => merged([A, OUTSIDE])),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(deps.discover).not.toHaveBeenCalled();
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
    expect(result.videos).toEqual({ articleExists: false, dispatched: 0, unsaved: 0 });
  });

  it('查找视频时带上正文占位，供 X 页面保留配上占位的推文视频', async () => {
    const slots = [{ src: 'blob:https://x.com/1' }];
    const deps = flowDeps({
      appendUnplacedVideos: false,
      extract: vi.fn(async () => selectionPage(slots)),
      discover: vi.fn(async () => merged([])),
    });
    await captureArticleWithVideos(deps);
    expect(deps.discover).toHaveBeenCalledWith(PAGE_URL, slots);
  });

  it('整页保存（默认）仍把正文外的视频追加到文末', async () => {
    const deps = flowDeps({
      extract: vi.fn(async () => selectionPage([{ src: A }])),
      discover: vi.fn(async () => merged([A, OUTSIDE])),
    });
    await captureArticleWithVideos(deps);
    const requests = deps.prefetchVideos.mock.calls[0][0] as Array<{ videoUrl: string; slot: number | null }>;
    expect(requests.map((request) => [request.videoUrl, request.slot])).toEqual([
      [A, 0],
      [OUTSIDE, null],
    ]);
  });
});

describe('保存整页时附带视频', () => {
  it('先下完视频再存文章，然后按文章 ID 提交；跳过的计入「未保存」', async () => {
    const deps = flowDeps();
    const onVideoDownloadStart = vi.fn();
    const result = await captureArticleWithVideos({ ...deps, onVideoDownloadStart });
    expect(deps.extract).toHaveBeenCalledWith(true);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(deps.prefetchVideos).toHaveBeenCalledWith([
      {
        videoUrl: 'https://cdn.example.com/a.mp4',
        pageUrl: PAGE_URL,
        pageTitle: '视频文章',
        slot: 0,
        name: 'a.mp4',
      },
    ]);
    expect(onVideoDownloadStart).toHaveBeenCalledWith(1);
    const prefetchOrder = deps.prefetchVideos.mock.invocationCallOrder[0];
    const sendOrder = deps.sendArticle.mock.invocationCallOrder[0];
    const commitOrder = deps.commitVideos.mock.invocationCallOrder[0];
    expect(prefetchOrder).toBeLessThan(sendOrder);
    expect(sendOrder).toBeLessThan(commitOrder);
    expect(deps.commitVideos).toHaveBeenCalledWith(['j0'], 'cap_new');
    expect(deps.discardVideos).not.toHaveBeenCalled();
    expect(result.videos).toEqual({ articleExists: false, dispatched: 1, unsaved: 1 });
    expect(result.probeFailed).toBe(false);
    expect(articleResultMessage('整页', result)).toBe('整页：新增 1，视频写入中 1，视频未保存 1');
  });

  it('不等上传结束（后台保存）时视频还在写入，不算完全保存', async () => {
    const result = await captureArticleWithVideos(flowDeps());
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(result.videos?.settled).toBeUndefined();
    expect(articleFullySaved(result.videos)).toBe(false);
  });

  it('等上传结束：全部写入后才算完全保存，文案改为「已写入」', async () => {
    const awaitVideosWritten = vi.fn(async () => ({ written: 1, failed: 0, unfinished: 0 }));
    const deps = flowDeps({ awaitVideosWritten });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(awaitVideosWritten).toHaveBeenCalledWith(['j0']);
    expect(awaitVideosWritten.mock.invocationCallOrder[0]).toBeGreaterThan(
      deps.commitVideos.mock.invocationCallOrder[0],
    );
    expect(articleFullySaved(result.videos)).toBe(true);
    expect(articleResultMessage('整页', result)).toBe('整页：新增 1，视频 1，视频未保存 1');
  });

  it('等上传结束：有视频写入失败或超时未完成时不算完全保存', async () => {
    const failed = flowDeps({ awaitVideosWritten: vi.fn(async () => ({ written: 0, failed: 1, unfinished: 0 })) });
    const failedResult = await captureArticleWithVideos(failed);
    if (failedResult.kind !== 'saved') throw new Error('应为 saved');
    expect(articleFullySaved(failedResult.videos)).toBe(false);
    expect(articleResultDetail(failedResult)).toBe('新增 1，视频失败 1，视频未保存 1');

    const slow = flowDeps({ awaitVideosWritten: vi.fn(async () => ({ written: 0, failed: 0, unfinished: 1 })) });
    const slowResult = await captureArticleWithVideos(slow);
    if (slowResult.kind !== 'saved') throw new Error('应为 saved');
    expect(articleFullySaved(slowResult.videos)).toBe(false);
    expect(articleResultDetail(slowResult)).toBe('新增 1，视频写入中 1，视频未保存 1');
  });

  it('等待上传结果抛错时按「仍在写入」处理，文章结果不受影响', async () => {
    const deps = flowDeps({ awaitVideosWritten: vi.fn(async () => Promise.reject(new Error('storage 不可用'))) });
    const result = await captureArticleWithVideos(deps);
    if (result.kind !== 'saved') throw new Error('应为 saved');
    expect(result.videos).toEqual({ articleExists: false, dispatched: 1, unsaved: 1 });
    expect(articleFullySaved(result.videos)).toBe(false);
  });

  it('没有视频要写入时文章送达即完全保存', () => {
    expect(articleFullySaved(null)).toBe(true);
    expect(articleFullySaved({ articleExists: true, dispatched: 0, unsaved: 0 })).toBe(true);
    expect(articleFullySaved({ articleExists: false, dispatched: 0, unsaved: 2 })).toBe(true);
  });

  it('有视频下载失败时整篇不保存，提示刷新页面后重试', async () => {
    const { logger, entries } = memoryLogger();
    const deps = flowDeps({
      logger,
      prefetchVideos: vi.fn(async () => ({
        ok: false as const,
        message: '视频下载失败：HTTP 403',
        downloadFailed: true,
      })),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result).toEqual({
      kind: 'video_failed',
      message: '文章未保存：视频下载失败：HTTP 403（视频地址可能已过期，请刷新页面后重试）',
    });
    expect(deps.sendArticle).not.toHaveBeenCalled();
    expect(deps.commitVideos).not.toHaveBeenCalled();
    await logger.flushed();
    const failed = entries.find((entry) => entry.event === 'article_video.failed');
    expect(failed?.details).toMatchObject({ stage: 'download' });
  });

  it('下载任务派发不出去（或抛错）时同样不保存文章，但不提示刷新', async () => {
    const deps = flowDeps({ prefetchVideos: vi.fn(async () => Promise.reject(new Error('后台无响应'))) });
    const result = await captureArticleWithVideos(deps);
    expect(result).toEqual({ kind: 'video_failed', message: '文章未保存：后台无响应' });
    expect(deps.sendArticle).not.toHaveBeenCalled();
  });

  it('体积超限被放弃的视频不算失败：文章照存，计入「未保存」', async () => {
    const deps = flowDeps({
      prefetchVideos: vi.fn(async () => ({ ok: true as const, jobIds: [], skipped: 1 })),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(deps.commitVideos).not.toHaveBeenCalled();
    expect(result.videos).toEqual({ articleExists: false, dispatched: 0, unsaved: 2 });
  });

  it('文章没送达（进离线队列）时丢弃已下载的视频', async () => {
    const deps = flowDeps({ sendArticle: vi.fn(async () => null) });
    const result = await captureArticleWithVideos(deps);
    expect(result).toEqual({ kind: 'not_saved' });
    expect(deps.discardVideos).toHaveBeenCalledWith(['j0']);
    expect(deps.commitVideos).not.toHaveBeenCalled();
  });

  it('发送文章抛错时丢弃已下载的视频并把错误抛出去', async () => {
    const deps = flowDeps({ sendArticle: vi.fn(async () => Promise.reject(new Error('桥断了'))) });
    await expect(captureArticleWithVideos(deps)).rejects.toThrow('桥断了');
    expect(deps.discardVideos).toHaveBeenCalledWith(['j0']);
  });

  it('提交失败时文章仍算保存成功，丢弃暂存并写诊断日志', async () => {
    const { logger, entries } = memoryLogger();
    const deps = flowDeps({
      logger,
      commitVideos: vi.fn(async () => ({ ok: false as const, message: '无法启动后台上传' })),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(result.report.items).toEqual(['cap_new']);
    expect(result.videos).toEqual({ articleExists: false, dispatched: 0, unsaved: 2 });
    expect(articleResultDetail(result)).toBe('新增 1，视频未保存 2');
    expect(deps.discardVideos).toHaveBeenCalledWith(['j0']);
    await logger.flushed();
    const failed = entries.find((entry) => entry.event === 'article_video.failed');
    expect(failed?.details).toMatchObject({ stage: 'commit' });
  });

  it('视频发现抛错也不影响文章；占位自带直链的视频照常下载', async () => {
    const deps = flowDeps({ discover: vi.fn(async () => Promise.reject(new Error('boom'))) });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(result.videos).toEqual({ articleExists: false, dispatched: 1, unsaved: 1 });
  });

  it('文章去重命中（没有新 ID）时丢弃已下载的视频，提示文章已存在', async () => {
    const deps = flowDeps({ sendArticle: vi.fn(async () => sent([], 1, 3)) });
    const result = await captureArticleWithVideos(deps);
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(deps.commitVideos).not.toHaveBeenCalled();
    expect(deps.discardVideos).toHaveBeenCalledWith(['j0']);
    expect(result.videos).toEqual({ articleExists: true, dispatched: 0, unsaved: 0 });
    expect(articleResultMessage('整页', result)).toBe('整页：文章已存在');
  });

  it('桌面端 protocol < 3 时不插占位、不发视频', async () => {
    expect(ARTICLE_VIDEO_MIN_PROTOCOL).toBe(3);
    expect(articleVideosEnabled(2)).toBe(false);
    expect(articleVideosEnabled(3)).toBe(true);
    const { logger, entries } = memoryLogger();
    const deps = flowDeps({ logger, probeProtocol: vi.fn(async () => 2) });
    const result = await captureArticleWithVideos(deps);
    expect(deps.extract).toHaveBeenCalledWith(false);
    expect(deps.discover).not.toHaveBeenCalled();
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(result.videos).toBeNull();
    expect(result.probeFailed).toBe(false);
    await logger.flushed();
    const skipped = entries.find((entry) => entry.event === 'article_video.skipped');
    expect(skipped?.details).toMatchObject({ reason: 'protocol_too_low', protocol: 2 });
  });

  it('协议探测第一次失败会重试一次，成功后照常带视频', async () => {
    const probeProtocol = vi.fn<() => Promise<number | null>>();
    probeProtocol.mockResolvedValueOnce(null).mockResolvedValueOnce(3);
    const deps = flowDeps({ probeProtocol });
    const result = await captureArticleWithVideos(deps);
    expect(probeProtocol).toHaveBeenCalledTimes(2);
    expect(deps.extract).toHaveBeenCalledWith(true);
    expect(result.kind).toBe('saved');
  });

  it('两次都探测不到时文章照存但不带视频：写诊断日志并提示', async () => {
    const { logger, entries } = memoryLogger();
    const probeProtocol = vi.fn(async () => null);
    const deps = flowDeps({ logger, probeProtocol });
    const result = await captureArticleWithVideos(deps);
    expect(probeProtocol).toHaveBeenCalledTimes(2);
    expect(deps.extract).toHaveBeenCalledWith(false);
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
    expect(result.kind).toBe('saved');
    if (result.kind !== 'saved') return;
    expect(result.probeFailed).toBe(true);
    expect(articleResultMessage('整页', result)).toBe(
      '整页：新增 1，未附带视频（没探测到桌面端版本，可重试）',
    );
    await logger.flushed();
    const skipped = entries.find((entry) => entry.event === 'article_video.skipped');
    expect(skipped?.details).toMatchObject({ reason: 'probe_failed' });
  });

  it('桌面端未运行时同样不插占位（文章走离线队列）', async () => {
    const deps = flowDeps({ probeProtocol: vi.fn(async () => null), sendArticle: vi.fn(async () => null) });
    const result = await captureArticleWithVideos(deps);
    expect(deps.extract).toHaveBeenCalledWith(false);
    expect(result.kind).toBe('not_saved');
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
  });

  it('提取失败直接返回错误', async () => {
    const deps = flowDeps({
      extract: vi.fn(async () => ({ url: PAGE_URL, title: '', extraction: { ok: false as const, error: '提取失败' } })),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result).toEqual({ kind: 'extract_failed', error: '提取失败', noSelection: false });
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
  });

  it('保存选中部分：选区已失效时带回 noSelection，不下视频也不保存', async () => {
    const deps = flowDeps({
      extract: vi.fn(async () => ({
        url: PAGE_URL,
        title: '',
        extraction: { ok: false as const, noSelection: true, error: '当前页面没有选中内容。' },
      })),
    });
    const result = await captureArticleWithVideos(deps);
    expect(result).toEqual({ kind: 'extract_failed', error: '当前页面没有选中内容。', noSelection: true });
    expect(deps.prefetchVideos).not.toHaveBeenCalled();
    expect(deps.sendArticle).not.toHaveBeenCalled();
  });
});

describe('文章保存结果文案：统一为「名称 数量」', () => {
  function summary(overrides: Partial<ArticleSaveSummary> = {}): ArticleSaveSummary {
    return { report: report(['cap_new']), imagesSent: 0, videos: null, probeFailed: false, ...overrides };
  }

  function failedImages(count: number): CaptureReport['failed'] {
    return Array.from({ length: count }, (_, i) => ({ url: `https://example.com/${i}.jpg`, reason: 'http_404' }));
  }

  it('各项为 0 时只显示「新增 N」', () => {
    expect(articleResultMessage('已保存文章', summary())).toBe('已保存文章：新增 1');
    const unchanged = summary({ videos: { articleExists: false, dispatched: 0, unsaved: 0 } });
    expect(articleResultDetail(unchanged)).toBe('新增 1');
  });

  it('图片数 = 发出的图片数 − 失败数，失败的单列「图片失败 N」', () => {
    expect(articleResultDetail(summary({ imagesSent: 3 }))).toBe('新增 1，图片 3');
    const partial = summary({ imagesSent: 3, report: { ...report(['cap_new']), failed: failedImages(1) } });
    expect(articleResultDetail(partial)).toBe('新增 1，图片 2，图片失败 1');
    const allFailed = summary({ imagesSent: 2, report: { ...report(['cap_new']), failed: failedImages(2) } });
    expect(articleResultDetail(allFailed)).toBe('新增 1，图片失败 2');
  });

  it('失败数多于发出数时图片数不为负', () => {
    const odd = summary({ imagesSent: 1, report: { ...report(['cap_new']), failed: failedImages(2) } });
    expect(articleResultDetail(odd)).toBe('新增 1，图片失败 2');
  });

  it('文章没有新建（去重且未带视频）时不计图片', () => {
    expect(articleResultDetail(summary({ report: report([], 1), imagesSent: 3 }))).toBe('新增 0，重复 1');
  });

  it('有 settled：写入、写入中、失败、未保存依次列出', () => {
    const videos = {
      articleExists: false,
      dispatched: 4,
      unsaved: 1,
      settled: { written: 2, failed: 1, unfinished: 1 },
    };
    const partial = summary({ imagesSent: 3, report: { ...report(['cap_new']), failed: failedImages(1) }, videos });
    expect(articleResultMessage('已保存文章', partial)).toBe(
      '已保存文章：新增 1，图片 2，图片失败 1，视频 2，视频写入中 1，视频失败 1，视频未保存 1',
    );
  });

  it('有 settled 时「视频写入中」取 unfinished，不看 dispatched', () => {
    const videos = { articleExists: false, dispatched: 2, unsaved: 0, settled: { written: 2, failed: 0, unfinished: 0 } };
    expect(articleResultDetail(summary({ imagesSent: 3, videos }))).toBe('新增 1，图片 3，视频 2');
  });

  it('没有 settled（后台不等结果）时交出去的视频都算「视频写入中」', () => {
    const videos = { articleExists: false, dispatched: 2, unsaved: 1 };
    expect(articleResultDetail(summary({ imagesSent: 1, videos }))).toBe('新增 1，图片 1，视频写入中 2，视频未保存 1');
  });

  it('joiner 用 「 · 」 时各项都用它连接', () => {
    const videos = { articleExists: false, dispatched: 1, unsaved: 1, settled: { written: 1, failed: 0, unfinished: 0 } };
    const partial = summary({ imagesSent: 2, report: { ...report(['cap_new']), failed: failedImages(1) }, videos });
    expect(articleResultDetail(partial, ' · ')).toBe('新增 1 · 图片 1 · 图片失败 1 · 视频 1 · 视频未保存 1');
  });

  it('不再出现「N 个视频」的写法', () => {
    const videos = { articleExists: false, dispatched: 3, unsaved: 2, settled: { written: 1, failed: 1, unfinished: 1 } };
    expect(articleResultDetail(summary({ imagesSent: 2, videos }))).not.toMatch(/\d+ 个视频/);
  });

  it('文章已存在时只说「文章已存在」，不列任何数量', () => {
    const videos = { articleExists: true, dispatched: 0, unsaved: 0 };
    const duplicate = summary({ report: report([], 1), imagesSent: 3, videos });
    expect(articleResultMessage('已保存文章', duplicate)).toBe('已保存文章：文章已存在');
    expect(articleResultDetail(duplicate, ' · ')).toBe('文章已存在');
  });

  it('没探测到桌面端版本：说明接在数量项之后（两种 joiner 都用「，」接）', () => {
    const probe = summary({ imagesSent: 2, probeFailed: true });
    expect(articleResultDetail(probe)).toBe('新增 1，图片 2，未附带视频（没探测到桌面端版本，可重试）');
    expect(articleResultDetail(probe, ' · ')).toBe('新增 1 · 图片 2，未附带视频（没探测到桌面端版本，可重试）');
  });

  it('流程把 sendArticle 带回的图片数传到结果里', async () => {
    const deps = flowDeps({
      sendArticle: vi.fn(async () => ({ report: { ...report(['cap_new']), failed: failedImages(1) }, imagesSent: 4 })),
      awaitVideosWritten: vi.fn(async () => ({ written: 1, failed: 0, unfinished: 0 })),
    });
    const result = await captureArticleWithVideos(deps);
    if (result.kind !== 'saved') throw new Error('应为 saved');
    expect(result.imagesSent).toBe(4);
    expect(articleResultMessage('已保存文章', result)).toBe(
      '已保存文章：新增 1，图片 3，图片失败 1，视频 1，视频未保存 1',
    );
  });
});

describe('通用保存数量项（图片等非文章路径）', () => {
  it('仍为「新增 N」「重复 N」「失败 N」，不带图片项', () => {
    const plain = { accepted: 2, duplicates: 0, failed: [], items: ['a', 'b'] };
    expect(captureReportCounts(plain)).toBe('新增 2');
    const mixed = { accepted: 1, duplicates: 2, failed: [{ url: 'u', reason: 'r' }], items: ['a'] };
    expect(captureReportCounts(mixed)).toBe('新增 1，重复 2，失败 1');
    expect(captureReportCounts(mixed, ' · ')).toBe('新增 1 · 重复 2 · 失败 1');
    expect(captureReportMessage('已存入 Fullfold', mixed)).toBe('已存入 Fullfold：新增 1，重复 2，失败 1');
  });
});
