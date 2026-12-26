// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
// @ts-expect-error -- 仓库未安装 @types/jsdom，运行期正常加载 jsdom
import { JSDOM } from 'jsdom';
import { describe, expect, it } from 'vitest';
import {
  assistantTurnsWithIndex,
  collectChatImages,
  extractChatArchive,
  probeChatPage,
  sliceChatArchive,
} from '../src/lib/aiChat/extract';
import { blobToDataUrl, promptNoteOf, resolveChatImageDataUrl } from '../src/lib/aiChat/images';
import { buildAiChatImagePayload, buildAiChatPayload } from '../src/lib/aiChat/payload';
import { aiChatContentResultMessage, aiChatPopupResultMessage } from '../src/lib/aiChat/messages';
import { chatPlainText, renderChatBlock, renderChatMarkdown } from '../src/lib/aiChat/render';
import { AI_CHAT_SITE_CONFIGS, detectAiChatSite, normalizeAiChatUrl } from '../src/lib/aiChat/sites';
import type { AiChatSiteId, ChatArchive } from '../src/lib/aiChat/types';

const samples: Array<{ id: AiChatSiteId; url: string; model: string; label: string }> = [
  { id: 'chatgpt', url: 'https://chatgpt.com/c/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1?model=gpt-5#bottom', model: 'GPT-5', label: 'ChatGPT' },
  { id: 'deepseek', url: 'https://chat.deepseek.com/a/chat/s/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'DeepSeek V3', label: 'DeepSeek' },
  { id: 'claude', url: 'https://claude.ai/chat/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Claude Sonnet 4.6', label: 'Claude' },
  { id: 'gemini', url: 'https://gemini.google.com/app/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Gemini 3 Pro', label: 'Gemini' },
  { id: 'doubao', url: 'https://www.doubao.com/chat/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: '豆包 1.8', label: '豆包' },
  { id: 'kimi', url: 'https://www.kimi.com/chat/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Kimi K2.5', label: 'Kimi' },
  { id: 'grok', url: 'https://grok.com/c/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Grok 4.1', label: 'Grok' },
  { id: 'perplexity', url: 'https://www.perplexity.ai/search/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Sonar Pro', label: 'Perplexity' },
  { id: 'qwen', url: 'https://chat.qwen.ai/c/4f5e82c1-9b8a-4f62-b36b-927e8e15f4b1', model: 'Qwen3-Max', label: '通义千问' },
];

const TITLE = '海岸拱廊的光影与构图';
const PROMPT =
  '海岸拱廊，晚霞下的暖砂岩、远山与柏树。低机位，长阴影横穿台阶，地中海旅行版画，细腻纸张颗粒。';
const NOW = '2026-12-25T13:00:00.000Z';

function loadFixture(id: AiChatSiteId, url: string): Document {
  const path = resolve(process.cwd(), 'test', 'fixtures', 'ai-chat', `${id}.html`);
  const dom = new JSDOM(readFileSync(path, 'utf-8'), { url });
  return dom.window.document;
}

function archiveFor(id: AiChatSiteId): { archive: ChatArchive; doc: Document; url: string } {
  const sample = samples.find((s) => s.id === id)!;
  const doc = loadFixture(id, sample.url);
  const extracted = extractChatArchive(doc, sample.url, { now: NOW });
  expect(extracted, `${id} 应识别为 AI 对话`).not.toBeNull();
  return { archive: extracted!.archive, doc, url: sample.url };
}

describe('AI 对话站点注册表与 URL 规范化', () => {
  it('9 个目标站点全部纳入且只接管对话页', () => {
    expect(AI_CHAT_SITE_CONFIGS.map((s) => s.id)).toEqual(samples.map((s) => s.id));
    for (const sample of samples) {
      expect(detectAiChatSite(sample.url)?.id).toBe(sample.id);
    }
    expect(detectAiChatSite('https://chatgpt.com/')).toBeNull();
    expect(detectAiChatSite('https://claude.ai/settings')).toBeNull();
    expect(detectAiChatSite('https://www.perplexity.ai/')).toBeNull();
    expect(detectAiChatSite('https://example.com/c/123')).toBeNull();
  });

  it('同对话 URL 去掉 query / hash / 尾斜杠后得到同一规范化地址', () => {
    expect(normalizeAiChatUrl('https://chatgpt.com/c/abc-123/?model=gpt-5#top')).toBe(
      'https://chatgpt.com/c/abc-123',
    );
    expect(normalizeAiChatUrl('https://chat.deepseek.com/a/chat/s/abc_123?x=1')).toBe(
      'https://chat.deepseek.com/a/chat/s/abc_123',
    );
    expect(normalizeAiChatUrl('https://claude.ai/chat/abc/')).toBe('https://claude.ai/chat/abc');
  });
});

describe('9 站点夹具整场抽取回归', () => {
  for (const sample of samples) {
    it(`${sample.id}：角色/轮次/思考折叠/代码语言/公式/表格/图片 Prompt 全保真且无侧栏输入框杂讯`, () => {
      const { archive } = archiveFor(sample.id);
      expect(archive.platform).toBe(sample.id);
      expect(archive.platform_label).toBe(sample.label);
      expect(archive.model).toBe(sample.model);
      expect(archive.title).toBe(TITLE);
      expect(archive.source_url).toBe(normalizeAiChatUrl(sample.url));
      expect(archive.captured_at).toBe(NOW);
      expect(archive.rounds.map((r) => r.index)).toEqual([0, 1, 2]);

      // 角色顺序与提问/回答配对 100% 正确。
      expect(archive.rounds[0]!.question).toContain('画一座海边拱廊');
      expect(archive.rounds[1]!.question).toContain('怎么根据太阳高度角计算柱子的投影');
      expect(archive.rounds[2]!.question).toContain('用 Rust 写一个计算影长的函数');
      // 用户配图保留在提问内。
      expect(archive.rounds[2]!.question).toContain(
        '![参考图](https://images.example.test/chat/user-ref.png)',
      );
      for (const round of archive.rounds) {
        const text = round.answer.map((b) => b.text).join('\n');
        expect(text).not.toContain('侧栏里的旧回答');
        expect(text).not.toContain('历史对话');
        expect(text).not.toContain('发送消息');
        expect(text).not.toContain('点赞');
        // 思考过程落为默认折叠结构。
        const thinking = round.answer.filter((b) => b.kind === 'thinking');
        expect(thinking.length).toBe(1);
        expect(thinking[0]!.collapsed).toBe(true);
        expect(thinking[0]!.text.length).toBeGreaterThan(8);
      }
      expect(archive.rounds[0]!.answer.find((b) => b.kind === 'thinking')!.text).toContain(
        '先确定海平线和消失点',
      );
      // 行内公式与块级公式原样保留。
      const inlinePara = archive.rounds[0]!.answer.find((b) => b.kind === 'paragraph')!;
      expect(inlinePara.text).toContain('$L = h / \\tan \\alpha$');
      const formulas = archive.rounds[0]!.answer.filter((b) => b.kind === 'formula');
      expect(formulas).toHaveLength(1);
      expect(formulas[0]!.text).toBe('L = \\frac{h}{\\tan\\alpha}');
      // Python / Rust 代码块与语言标识。
      const py = archive.rounds[0]!.answer.find((b) => b.kind === 'code')!;
      expect(py.lang).toBe('python');
      expect(py.text).toContain('from math import radians, tan');
      const rust = archive.rounds[1]!.answer.find((b) => b.kind === 'code')!;
      expect(rust.lang).toBe('rust');
      expect(rust.text).toContain('fn shadow_len(h: f64, deg: f64) -> f64');
      // Markdown 表格。
      const table = archive.rounds[0]!.answer.find((b) => b.kind === 'table')!;
      expect(table.text).toContain('| 时间 | 光线 | 画面重点 |');
      expect(table.text).toContain('| --- | --- | --- |');
      expect(table.text).toContain('| 黄昏 | 暖逆光 | 石阶投影 |');
      // 引用与参考来源链接。
      expect(archive.rounds[0]!.answer.some((b) => b.kind === 'quote')).toBe(true);
      expect(archive.rounds[0]!.answer.some((b) => b.kind === 'paragraph' && b.text.includes('[Shadow docs](https://docs.example.test/shadow)'))).toBe(true);
      // AI 生成图 + Prompt 元信息。
      const image = archive.rounds[0]!.answer.find((b) => b.kind === 'image')!;
      expect(image.url).toBe('https://images.example.test/chat/arcade.png');
      expect(image.alt).toBe('夕阳下海边拱廊与柏树');
      expect(image.prompt).toBe(PROMPT);
      expect(image.width).toBe(1200);
      expect(image.height).toBe(525);
      // 图片清单：AI 生成图（带 Prompt）+ 用户配图，去重。
      const images = collectChatImages(archive);
      expect(images.map((i) => i.url)).toEqual([
        'https://images.example.test/chat/arcade.png',
        'https://images.example.test/chat/user-ref.png',
      ]);
      expect(images[0]!.prompt).toBe(PROMPT);
      expect(images[1]!.prompt).toBe('');
    });
  }

  it('站点改版专属选择器失效时回退通用结构化抽取，不静默丢内容', () => {
    const html = `<!doctype html><html><body><main>
      <div data-role="user"><p>通用回退提问</p></div>
      <div data-role="assistant"><div><p>通用回退回答</p><details><summary>思考过程</summary><p>先想一步</p></details></div></div>
    </main></body></html>`;
    const doc = new JSDOM(html, { url: 'https://chatgpt.com/c/fallback-case' }).window.document;
    const extracted = extractChatArchive(doc, 'https://chatgpt.com/c/fallback-case', { now: NOW });
    expect(extracted).not.toBeNull();
    expect(extracted!.archive.rounds).toHaveLength(1);
    expect(extracted!.archive.rounds[0]!.question).toBe('通用回退提问');
    expect(extracted!.archive.rounds[0]!.answer.some((b) => b.kind === 'paragraph' && b.text === '通用回退回答')).toBe(true);
    expect(extracted!.archive.rounds[0]!.answer.some((b) => b.kind === 'thinking' && b.collapsed === true)).toBe(true);
  });
});

describe('粒度切片、Markdown 渲染与图片落盘载荷', () => {
  it('单条回答 / 单轮问答 / 勾选轮次 / 划选片段各自只产出对应范围', () => {
    const { archive } = archiveFor('deepseek');
    const answerOnly = sliceChatArchive(archive, { scope: 'answer', roundIndex: 1 });
    expect(answerOnly.scope).toBe('answer');
    expect(answerOnly.rounds).toHaveLength(1);
    expect(answerOnly.rounds[0]!.index).toBe(1);
    expect(answerOnly.rounds[0]!.question).toBe('');
    expect(answerOnly.rounds[0]!.answer.some((b) => b.kind === 'code' && b.lang === 'rust')).toBe(true);

    const oneRound = sliceChatArchive(archive, { scope: 'round', roundIndex: 0 });
    expect(oneRound.rounds).toHaveLength(1);
    expect(oneRound.rounds[0]!.question).toContain('画一座海边拱廊');
    expect(oneRound.rounds[0]!.answer.length).toBeGreaterThan(3);

    const selected = sliceChatArchive(archive, { scope: 'selected', rounds: [0, 2] });
    expect(selected.rounds.map((r) => r.index)).toEqual([0, 2]);

    const clip = sliceChatArchive(archive, {
      scope: 'clip',
      clip: '把太阳放在右侧三分线上，让拱门的阴影把视线引向海面。',
      clipRoundIndex: 1,
    });
    expect(clip.clip).toContain('右侧三分线');
    expect(clip.rounds).toHaveLength(1);
    expect(clip.rounds[0]!.answer).toEqual([
      { kind: 'paragraph', text: '把太阳放在右侧三分线上，让拱门的阴影把视线引向海面。' },
    ]);
    expect(renderChatMarkdown(clip)).toContain('> 把太阳放在右侧三分线上');
    expect(renderChatMarkdown(clip)).not.toContain('我的提问');
  });

  it('整场 Markdown 保留思考折叠、代码语言、公式与表格，并作为载荷提交结构化 chat', () => {
    const { archive } = archiveFor('chatgpt');
    const markdown = renderChatMarkdown(archive);
    expect(markdown.startsWith(`# ${TITLE}`)).toBe(true);
    expect(markdown).toContain('## 第 3 轮');
    expect(markdown).toContain('<details>\n<summary>思考过程 · 点击展开</summary>');
    expect(markdown).toContain('```python\n');
    expect(markdown).toContain('```rust\n');
    expect(markdown).toContain('$$\nL = \\frac{h}{\\tan\\alpha}\n$$');
    expect(markdown).toContain('| 时间 | 光线 | 画面重点 |');
    expect(markdown).toContain(`生成 Prompt：${PROMPT}`);

    const { payload } = buildAiChatPayload(archive, { tags: ['AI对话'], folders: ['f1'] });
    expect(payload.kind).toBe('article');
    expect(payload.article.chat).toEqual(archive);
    expect(payload.article.markdown).toBe(markdown);
    expect(payload.source.url).toBe(archive.source_url);
    expect(payload.source.title).toBe(TITLE);
    expect(payload.tags).toEqual(['AI对话']);
    expect(payload.folders).toEqual(['f1']);
    expect(payload.images.map((i) => i.url)).toEqual([
      'https://images.example.test/chat/arcade.png',
      'https://images.example.test/chat/user-ref.png',
    ]);
    // 带 Prompt 的图片元信息随载荷保留。
    expect(payload.images[0]!.caption).toBe(`Prompt：${PROMPT}`);
  });

  it('单图收进图库载荷把对应 Prompt 写入备注（复用现有图库备注能力）', () => {
    const { archive } = archiveFor('qwen');
    const images = collectChatImages(archive);
    expect(promptNoteOf(images[0]!)).toBe(`Prompt：${PROMPT}`);
    const payload = buildAiChatImagePayload(archive, images[0]!);
    expect(payload.kind).toBe('images');
    expect(payload.source.url).toBe(archive.source_url);
    expect(payload.images).toHaveLength(1);
    expect(payload.images[0]!.url).toBe('https://images.example.test/chat/arcade.png');
    expect(payload.note).toBe(`Prompt：${PROMPT}`);
    const userImagePayload = buildAiChatImagePayload(archive, images[1]!);
    expect(userImagePayload.note).toBeUndefined();
  });

  it('页内探测返回轮次预览与生成图数量（供 Popup 勾选）', () => {
    const { doc, url } = archiveFor('gemini');
    const probe = probeChatPage(doc, url)!;
    expect(probe.site).toBe('gemini');
    expect(probe.rounds).toHaveLength(3);
    expect(probe.rounds[0]!.hasImage).toBe(true);
    expect(probe.rounds[0]!.hasCode).toBe(true);
    expect(probe.rounds[0]!.hasTable).toBe(true);
    expect(probe.rounds[0]!.hasThinking).toBe(true);
    expect(probe.imageCount).toBe(2);
    expect(probe.model).toBe('Gemini 3 Pro');
  });
});

describe('图片字节解析：登录态 fetch / Blob / Canvas 兜底', () => {
  const png = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);

  it('Blob 地址先 fetch 转 data URL；失败回退 Canvas', async () => {
    const blob = new Blob([png], { type: 'image/png' });
    const fromFetch = await resolveChatImageDataUrl('blob:https://chatgpt.com/abc', {
      fetchBlob: async () => blob,
    });
    expect(fromFetch?.via).toBe('fetch');
    expect(fromFetch?.dataUrl.startsWith('data:image/png;base64,')).toBe(true);

    const fromCanvas = await resolveChatImageDataUrl('blob:https://chatgpt.com/def', {
      fetchBlob: async () => null,
      canvasDataUrl: async () => 'data:image/png;base64,AAAA',
    });
    expect(fromCanvas).toEqual({ dataUrl: 'data:image/png;base64,AAAA', via: 'canvas' });
  });

  it('短时效 http 图片带凭据抓取失败时回退 Canvas；data: 直接透传', async () => {
    const blob = new Blob([png], { type: 'image/png' });
    const served = await resolveChatImageDataUrl('https://images.example.test/chat/arcade.png', {
      fetchBlob: async () => blob,
    });
    expect(served?.via).toBe('fetch');
    const inline = await resolveChatImageDataUrl('data:image/png;base64,AAAA');
    expect(inline).toEqual({ dataUrl: 'data:image/png;base64,AAAA', via: 'inline' });
    const canvas = await resolveChatImageDataUrl('https://images.example.test/protected.png', {
      fetchBlob: async () => null,
      canvasDataUrl: async () => 'data:image/png;base64,BBBB',
    });
    expect(canvas?.via).toBe('canvas');
    const both = await blobToDataUrl(new Blob([png], { type: 'image/png' }));
    expect(both).toBe(`data:image/png;base64,${Buffer.from(png).toString('base64')}`);
  });
});


describe('返修阻断回归：x.com Grok 会话隔离 / 空 user turn 配对 / MathJax 与思考块 / 渲染对齐', () => {
  it('x.com Grok 规范化保留会话 ID：不同会话不同地址，查询串与路径写法归一', () => {
    const a = normalizeAiChatUrl('https://x.com/i/grok?conversation=conv-alpha&ref=share');
    const b = normalizeAiChatUrl('https://x.com/i/grok?conversation=conv-beta');
    expect(a).toBe('https://x.com/i/grok/conv-alpha');
    expect(b).toBe('https://x.com/i/grok/conv-beta');
    expect(a).not.toBe(b);
    expect(normalizeAiChatUrl('https://x.com/i/grok/conv-alpha#top')).toBe(a);
    expect(normalizeAiChatUrl('https://x.com/i/grok/?conversation=conv-alpha')).toBe(a);
    expect(normalizeAiChatUrl('https://x.com/i/grok?foo=bar')).toBe('https://x.com/i/grok');
    expect(detectAiChatSite('https://x.com/i/grok?conversation=conv-alpha')?.id).toBe('grok');
  });

  it('x.com Grok 抽取把 source_url 规范化为带会话 ID 的地址', () => {
    const html = `<!doctype html><html><head><title>Grok 对话</title></head><body><main>
      <div data-testid="user-message"><p>第一条提问</p></div>
      <div data-testid="assistant-message"><p>第一条回答</p></div>
    </main></body></html>`;
    const doc = new JSDOM(html, { url: 'https://x.com/i/grok?conversation=conv-xyz' }).window.document;
    const extracted = extractChatArchive(doc, 'https://x.com/i/grok?conversation=conv-xyz', { now: NOW })!;
    expect(extracted.archive.platform).toBe('grok');
    expect(extracted.archive.source_url).toBe('https://x.com/i/grok/conv-xyz');
    expect(extracted.archive.rounds).toHaveLength(1);
  });

  it('MathJax display="true" 识别为块级公式，ChatGPT 思考块选择器可抽取并默认折叠', () => {
    const html = `<!doctype html><html><body><main>
      <div data-message-author-role="user"><p>质能方程是什么？</p></div>
      <div data-message-author-role="assistant"><div class="markdown">
        <div data-testid="thinking-block"><p>先回忆狭义相对论。</p></div>
        <p>公式如下：</p>
        <mjx-container display="true"><annotation encoding="application/x-tex">E = mc^2</annotation></mjx-container>
      </div></div>
    </main></body></html>`;
    const doc = new JSDOM(html, { url: 'https://chatgpt.com/c/mathjax-case' }).window.document;
    const extracted = extractChatArchive(doc, 'https://chatgpt.com/c/mathjax-case', { now: NOW })!;
    const answer = extracted.archive.rounds[0]!.answer;
    const thinking = answer.find((b) => b.kind === 'thinking');
    expect(thinking?.collapsed).toBe(true);
    expect(thinking?.text).toContain('先回忆狭义相对论');
    const formula = answer.find((b) => b.kind === 'formula');
    expect(formula?.text).toBe('E = mc^2');
    expect(answer.some((b) => b.kind === 'paragraph' && b.text.includes('$E = mc^2$'))).toBe(false);
  });

  it('空 user turn 不造成轮次序号错位：页内按钮/划选归属与整场归档同口径', () => {
    const html = `<!doctype html><html><body><main>
      <div data-testid="user-message"><p>第一问</p></div>
      <div data-testid="assistant-message"><p>第一答</p></div>
      <div data-testid="user-message"><button>复制</button></div>
      <div data-testid="assistant-message"><p>第二答</p></div>
      <div data-testid="user-message"><p>第三问</p></div>
      <div data-testid="assistant-message"><p>第三答</p></div>
    </main></body></html>`;
    const url = 'https://www.kimi.com/chat/empty-user-turn';
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW })!;
    expect(extracted.archive.rounds.map((r) => r.index)).toEqual([0, 1, 2]);
    expect(extracted.archive.rounds[0]!.question).toBe('第一问');
    expect(extracted.archive.rounds[1]!.question).toBe('');
    expect(extracted.archive.rounds[2]!.question).toBe('第三问');
    const turns = assistantTurnsWithIndex(doc, url);
    expect(turns.map((t) => t.roundIndex)).toEqual([0, 1, 2]);
    expect(turns[1]!.el.textContent).toContain('第二答');
  });

  it('TS 渲染与核心对齐：引用空白处理、空标题 source 块兜底', () => {
    expect(renderChatBlock({ kind: 'quote', text: '  > 引用一\n 引用二' })).toBe('> 引用一\n>  引用二');
    expect(renderChatBlock({ kind: 'source', text: '  ', url: 'https://docs.example.test/a' })).toBe(
      '- [https://docs.example.test/a](https://docs.example.test/a)',
    );
    expect(renderChatBlock({ kind: 'source', title: '  标题  ', text: '正文', url: 'https://docs.example.test/b' })).toBe(
      '- [  标题  ](https://docs.example.test/b)',
    );
    expect(renderChatBlock({ kind: 'source', text: '  纯文本  ' })).toBe('- 纯文本');
  });
});

describe('2026-12 实站结构回归（合成夹具）与公开分享链接', () => {
  it('分享链接纳入识别，且与登录对话 URL 保守分离（不同 ID 不合并）', () => {
    expect(detectAiChatSite('https://chatgpt.com/share/abc-123')?.id).toBe('chatgpt');
    expect(detectAiChatSite('https://chat.deepseek.com/share/abc_123')?.id).toBe('deepseek');
    expect(detectAiChatSite('https://chatgpt.com/share/')).toBeNull();
    expect(normalizeAiChatUrl('https://chatgpt.com/share/abc-123?utm=1#top')).toBe(
      'https://chatgpt.com/share/abc-123',
    );
    expect(normalizeAiChatUrl('https://chatgpt.com/c/abc-123?model=gpt-5')).toBe(
      'https://chatgpt.com/c/abc-123',
    );
    expect(normalizeAiChatUrl('https://chatgpt.com/share/abc-123')).not.toBe(
      normalizeAiChatUrl('https://chatgpt.com/c/abc-123'),
    );
    expect(normalizeAiChatUrl('https://chatgpt.com/share/other')).not.toBe(
      normalizeAiChatUrl('https://chatgpt.com/share/abc-123'),
    );
    expect(normalizeAiChatUrl('https://chat.deepseek.com/share/abc_123?x=1')).toBe(
      'https://chat.deepseek.com/share/abc_123',
    );
    expect(normalizeAiChatUrl('https://chat.deepseek.com/a/chat/s/abc_123')).toBe(
      'https://chat.deepseek.com/a/chat/s/abc_123',
    );
    expect(normalizeAiChatUrl('https://chat.deepseek.com/share/abc_123')).not.toBe(
      normalizeAiChatUrl('https://chat.deepseek.com/a/chat/s/abc_123'),
    );
    expect(normalizeAiChatUrl('https://chat.deepseek.com/share/other')).not.toBe(
      normalizeAiChatUrl('https://chat.deepseek.com/share/abc_123'),
    );
  });

  it('ChatGPT 2026 结构：li[data-message-role] / [data-cot] / data-code-language 全保真', () => {
    const url = 'https://chatgpt.com/share/abc-123';
    const html = readFileSync(resolve(process.cwd(), 'test', 'fixtures', 'ai-chat', 'chatgpt-2026.html'), 'utf-8');
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW });
    expect(extracted).not.toBeNull();
    const archive = extracted!.archive;
    expect(archive.platform).toBe('chatgpt');
    expect(archive.title).toBe('模板语法速查');
    expect(archive.model).toBe('GPT-5.2');
    expect(archive.source_url).toBe('https://chatgpt.com/share/abc-123');
    expect(archive.rounds.map((r) => r.index)).toEqual([0, 1]);
    expect(archive.rounds[0]!.question).toContain('画一座海边拱廊');
    expect(archive.rounds[1]!.question).toContain('用 Rust 写影长函数');
    expect(archive.rounds[1]!.question).toContain('![参考图](https://images.example.test/chat/user-ref.png)');

    const answer0 = archive.rounds[0]!.answer;
    const thinking = answer0.find((b) => b.kind === 'thinking');
    expect(thinking?.collapsed).toBe(true);
    expect(thinking?.text).toContain('思考了 8 秒');
    expect(answer0.some((b) => b.kind === 'paragraph' && b.text.includes('思考了 8 秒'))).toBe(false);
    const py = answer0.find((b) => b.kind === 'code')!;
    expect(py.lang).toBe('python');
    expect(py.text).toContain('from math import radians, tan');
    expect(answer0.some((b) => b.kind === 'paragraph' && b.text.trim() === 'python')).toBe(false);
    const image = answer0.find((b) => b.kind === 'image')!;
    expect(image.url).toBe('https://images.example.test/chat/arcade.png');
    expect(image.prompt).toBe('合成提示词：海边拱廊与长影。');
    expect(answer0.some((b) => b.kind === 'table')).toBe(true);
    expect(answer0.some((b) => b.kind === 'quote')).toBe(true);

    const answer1 = archive.rounds[1]!.answer;
    const rust = answer1.find((b) => b.kind === 'code')!;
    expect(rust.lang).toBe('rust');
    expect(answer1.some((b) => b.kind === 'formula' && b.text === 'L = \\frac{h}{\\tan\\alpha}')).toBe(true);
    const all = JSON.stringify(archive);
    expect(all).not.toContain('侧栏里的旧回答');
    expect(all).not.toContain('给 chatgpt 发送消息');
    expect(all).not.toContain('发送');
  });

  it('DeepSeek 2026 结构：.ds-message 无 data-role / .ds-think-content / 代码横幅不泄漏', () => {
    const url = 'https://chat.deepseek.com/share/abc_123';
    const html = readFileSync(resolve(process.cwd(), 'test', 'fixtures', 'ai-chat', 'deepseek-2026.html'), 'utf-8');
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW });
    expect(extracted).not.toBeNull();
    const archive = extracted!.archive;
    expect(archive.platform).toBe('deepseek');
    expect(archive.title).toBe('模板语法速查');
    expect(archive.model).toBe('DeepSeek V4');
    expect(archive.source_url).toBe('https://chat.deepseek.com/share/abc_123');
    expect(archive.rounds.map((r) => r.index)).toEqual([0, 1]);
    expect(archive.rounds[0]!.question).toContain('画一座海边拱廊');
    expect(archive.rounds[1]!.question).toContain('用 Rust 写影长函数');
    expect(archive.rounds[1]!.question).toContain('![参考图](https://images.example.test/chat/user-ref.png)');

    const answer0 = archive.rounds[0]!.answer;
    const thinking = answer0.find((b) => b.kind === 'thinking');
    expect(thinking?.collapsed).toBe(true);
    expect(thinking?.text).toContain('先确定海平线和消失点');
    expect(JSON.stringify(answer0)).not.toContain('已思考');
    const py = answer0.find((b) => b.kind === 'code')!;
    expect(py.lang).toBe('python');
    expect(py.text).toContain('from math import radians, tan');
    expect(answer0.some((b) => b.kind === 'paragraph' && b.text.trim() === 'python')).toBe(false);
    const image = answer0.find((b) => b.kind === 'image')!;
    expect(image.url).toBe('https://images.example.test/chat/arcade.png');
    expect(image.prompt).toBe('合成提示词：海边拱廊与长影。');
    expect(answer0.some((b) => b.kind === 'table')).toBe(true);

    const answer1 = archive.rounds[1]!.answer;
    const rust = answer1.find((b) => b.kind === 'code')!;
    expect(rust.lang).toBe('rust');
    expect(answer1.some((b) => b.kind === 'formula' && b.text === 'L = \\frac{h}{\\tan\\alpha}')).toBe(true);
    const all = JSON.stringify(archive);
    expect(all).not.toContain('历史对话');
    expect(all).not.toContain('展开');
  });
});

describe('真实样本三处噪声最小回归（合成夹具）', () => {
  it('DeepSeek 网页引用 site-icons 小图标不进正文图片；普通 CDN 图与用户上传图保留', () => {
    const url = 'https://chat.deepseek.com/share/noise-icons';
    const html = `<!doctype html><html><head><title>引用噪声 - DeepSeek</title></head><body>
      <div class="ds-chat-title">引用噪声</div>
      <div class="ds-virtual-list">
        <div class="ds-message">
          <div class="ds-collapsible-text"><div><span>查一下资料并总结。</span></div></div>
        </div>
        <div class="ds-message">
          <div class="ds-markdown ds-assistant-message-main-content">
            <p>正文第一段。</p>
            <div class="_287b564">
              <img data-src="https://cdn.deepseek.com/site-icons/example.test" alt="引用站点">
              <div class="_8e95474 site_logo_back"><img src="https://cdn.deepseek.com/site-icons/wikipedia.org" alt="" class="site_logo_img"></div>
              <div class="_8e95474 site_logo_back"><img src="https://cdn.deepseek.com/site-icons/espn.com" alt="" class="site_logo_img"></div>
            </div>
            <p>继续正文。</p>
            <figure class="art">
              <img src="//cdn.deepseek.com/site-icons/example.test" alt="引用站点">
              <img src="https://cdn.deepseek.com/illustrations/real-chart.png" alt="正文图表" width="800" height="600">
            </figure>
          </div>
        </div>
        <div class="ds-message">
          <div class="ds-collapsible-text"><div><span>再看这张截图。</span></div></div>
          <figure class="user-upload"><img src="https://files.deepseeksvc.com/api/file?file_id=abc" alt="上传截图" width="640" height="480"></figure>
        </div>
      </div>
    </body></html>`;
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW });
    expect(extracted).not.toBeNull();
    const archive = extracted!.archive;
    expect(archive.rounds).toHaveLength(2);

    const answerImages = archive.rounds[0]!.answer.filter((b) => b.kind === 'image');
    expect(answerImages.map((b) => b.url)).toEqual(['https://cdn.deepseek.com/illustrations/real-chart.png']);
    expect(JSON.stringify(archive)).not.toContain('site-icons');
    expect(JSON.stringify(archive)).not.toContain('site_logo_img');
    expect(archive.rounds[0]!.answer.some((b) => b.kind === 'paragraph' && b.text.includes('正文第一段'))).toBe(true);
    expect(archive.rounds[0]!.answer.some((b) => b.kind === 'paragraph' && b.text.includes('继续正文'))).toBe(true);
    expect(archive.rounds[1]!.question).toContain('![上传截图](https://files.deepseeksvc.com/api/file?file_id=abc)');

    const collected = collectChatImages(archive).map((image) => image.url);
    expect(collected).toContain('https://cdn.deepseek.com/illustrations/real-chart.png');
    expect(collected).toContain('https://files.deepseeksvc.com/api/file?file_id=abc');
    expect(collected.some((u) => u.includes('site-icons'))).toBe(false);
    expect(probeChatPage(doc, url)?.imageCount).toBe(2);
  });

  it('ChatGPT 隐藏的下载失败 alert 不采作图片 Prompt，可见 Prompt 仍保留', () => {
    const url = 'https://chatgpt.com/share/hidden-alert';
    const html = `<!doctype html><html><head><title>隐藏提示测试 - ChatGPT</title></head><body>
      <main><ol data-conversation-transcript>
        <li data-message-role="user"><div><p>draw a character sheet</p></div></li>
        <li data-message-role="assistant"><div class="answer-body">
          <p>Here it is.</p>
          <figure class="art">
            <img src="blob:https://chatgpt.com/generated-hidden-alert" alt="使用 ChatGPT 创建的共享图像" width="1055" height="1491">
            <figcaption>
              <button type="button" aria-label="下载图像">下载</button>
              <div hidden><p data-role="prompt">隐藏的候选提示</p></div>
              <div role="alert"><p data-role="prompt">无法下载图像。请重试。</p></div>
            </figcaption>
          </figure>
          <figure class="art">
            <img src="https://images.example.test/with-caption.png" alt="带说明图">
            <figcaption>Prompt：可见的<strong>真实</strong>提示词</figcaption>
          </figure>
        </div></li>
      </ol></main>
    </body></html>`;
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW });
    expect(extracted).not.toBeNull();
    const archive = extracted!.archive;
    const images = archive.rounds[0]!.answer.filter((b) => b.kind === 'image');
    expect(images).toHaveLength(2);
    expect(images[0]!.alt).toBe('使用 ChatGPT 创建的共享图像');
    expect(images[0]!.prompt).toBeUndefined();
    expect(images[1]!.prompt).toBe('可见的真实提示词');
    expect(JSON.stringify(archive)).not.toContain('无法下载图像');
    expect(renderChatMarkdown(archive)).not.toContain('无法下载图像');
  });

  it('条目摘要与扩展预览隐藏原始 blob URL；归档仍保留 blob 供取图，本地化后真实图引用与正文完整', () => {
    const url = 'https://chatgpt.com/share/blob-preview';
    const html = `<!doctype html><html><head><title>blob 预览测试 - ChatGPT</title></head><body>
      <main><ol data-conversation-transcript>
        <li data-message-role="user"><div>
          <button type="button" data-user-message-bubble="">
            <p>create a character sheet for this guy</p>
            <img src="blob:https://chatgpt.com/upload-uuid" alt="已上传一张图像" width="1536" height="2048">
          </button>
          <button type="button"><img src="https://images.example.test/popup-control.png" alt="控件图标">下载</button>
        </div></li>
        <li data-message-role="assistant"><div class="answer-body">
          <p>Here is the character sheet.</p>
          <figure class="art"><img src="blob:https://chatgpt.com/generated-uuid" alt="使用 ChatGPT 创建的共享图像" width="1055" height="1491"><figcaption><p role="alert" hidden>无法下载图像。请重试。</p></figcaption></figure>
        </div></li>
      </ol></main>
    </body></html>`;
    const doc = new JSDOM(html, { url }).window.document;
    const extracted = extractChatArchive(doc, url, { now: NOW });
    expect(extracted).not.toBeNull();
    const archive = extracted!.archive;
    // 归档保留原始 blob 地址，供扩展取图字节和核心映射到本地文件。
    expect(archive.rounds[0]!.question).toContain('![已上传一张图像](blob:https://chatgpt.com/upload-uuid)');
    expect(archive.rounds[0]!.answer.find((b) => b.kind === 'image')?.url).toBe(
      'blob:https://chatgpt.com/generated-uuid',
    );

    const probe = probeChatPage(doc, url);
    expect(probe).not.toBeNull();
    expect(probe!.imageCount).toBe(2);
    expect(probe!.rounds[0]!.hasImage).toBe(true);
    expect(archive.rounds[0]!.question).not.toContain('下载');
    expect(probe!.rounds[0]!.question).toContain('create a character sheet for this guy');
    expect(probe!.rounds[0]!.question).toContain('已上传一张图像');
    expect(probe!.rounds[0]!.question).not.toContain('blob:');
    expect(probe!.rounds[0]!.answer).not.toContain('blob:');

    const built = buildAiChatPayload(archive);
    expect(built.payload.source.excerpt).toContain('create a character sheet for this guy');
    expect(built.payload.source.excerpt).not.toContain('blob:');
    expect(chatPlainText(archive)).toContain('create a character sheet for this guy');
    expect(chatPlainText(archive)).not.toContain('blob:');
    // 真实图片仍进入取图清单（blob 保留给 content script fetch/Canvas 本地化）。
    expect(built.payload.images.map((i) => i.url)).toEqual(
      expect.arrayContaining(['blob:https://chatgpt.com/upload-uuid', 'blob:https://chatgpt.com/generated-uuid']),
    );

    // 核心映射后的本地文件引用和实际正文必须保留。
    const localized: ChatArchive = JSON.parse(JSON.stringify(archive));
    localized.rounds[0]!.question = localized.rounds[0]!.question.replace(
      'blob:https://chatgpt.com/upload-uuid',
      'files/inline/upload-uuid.webp',
    );
    const generated = localized.rounds[0]!.answer.find((b) => b.kind === 'image')!;
    generated.local_path = 'files/inline/generated-uuid.png';
    const md = renderChatMarkdown(localized);
    expect(md).toContain('![已上传一张图像](files/inline/upload-uuid.webp)');
    expect(md).toContain('![使用 ChatGPT 创建的共享图像](files/inline/generated-uuid.png)');
    expect(md).toContain('create a character sheet for this guy');
    expect(md).not.toContain('blob:');
    expect(md).not.toContain('无法下载图像');
    expect(chatPlainText(localized)).toContain('Here is the character sheet.');
    expect(chatPlainText(localized)).not.toContain('blob:');
  });
});

describe('AI 对话纯文本预览', () => {
  it('只清理临时图片和地址，保留正文里的字面量与代码缩进', () => {
    const { archive } = archiveFor('chatgpt');
    archive.rounds = [{
      index: 0,
      question: '说明 blob: 只是协议名。\n![上传图](blob:https://chatgpt.com/upload-uuid)',
      answer: [
        { kind: 'code', text: 'if ready:\n    keep("blob:example")' },
        { kind: 'paragraph', text: '预览地址 <blob:null/generated-uuid>' },
      ],
    }];

    const text = chatPlainText(archive);
    expect(text).toContain('说明 blob: 只是协议名。\n上传图');
    expect(text).toContain('if ready:\n    keep("blob:example")');
    expect(text).not.toContain('generated-uuid');
    expect(text).not.toContain('<>');
    expect(renderChatMarkdown(archive)).toContain('blob:https://chatgpt.com/upload-uuid');
  });
});


describe('AI 对话保存结果提示与范围一致', () => {
  const exists = { ok: true, outcome: 'exists' as const };
  const saved = { ok: true, outcome: 'saved' as const };

  it('同范围重复保存按范围提示已是最新，不把所有情况都说成没有新轮次', () => {
    expect(aiChatContentResultMessage(exists, 'whole', 5)).toBe('已是最新，没有新轮次需要追加');
    expect(aiChatContentResultMessage(exists, 'answer', 1)).toBe('已是最新，这条 AI 回答已在库中');
    expect(aiChatContentResultMessage(exists, 'round', 1)).toBe('已是最新，本轮问答已在库中');
    expect(aiChatContentResultMessage(exists, 'selected', 2)).toBe('已是最新，所选轮次已在库中');
    expect(aiChatContentResultMessage(exists, 'clip', 1)).toBe('已是最新，所选片段已在库中');
    expect(aiChatContentResultMessage(exists, 'image', 1)).toBe('已是最新，图片已在库中');
  });

  it('保存成功提示按原范围描述，不把单答或片段说成整场', () => {
    expect(aiChatContentResultMessage(saved, 'whole', 5)).toBe('已存整场对话（5 轮）至 Fullfold');
    expect(aiChatContentResultMessage(saved, 'answer', 1)).toBe('已存 AI 回答至 Fullfold');
    expect(aiChatContentResultMessage(saved, 'round', 1)).toBe('已存 1 轮问答至 Fullfold');
    expect(aiChatContentResultMessage(saved, 'selected', 2)).toBe('已存 2 轮问答至 Fullfold');
    expect(aiChatContentResultMessage(saved, 'clip', 1)).toBe('片段与来源已保存');
  });

  it('Popup 重复提示按所选范围区分，离线提示保持原语义', () => {
    expect(aiChatPopupResultMessage(exists, 'whole', 5, 2)).toBe('已是最新，没有新轮次需要追加');
    expect(aiChatPopupResultMessage(exists, 'selected', 5, 2)).toBe('已是最新，所选轮次已在库中');
    expect(aiChatPopupResultMessage(exists, 'clip', 5, 2)).toBe('已是最新，所选片段已在库中');
    expect(aiChatPopupResultMessage({ ok: true, outcome: 'queued' }, 'whole', 5, 2)).toBe('桌面端暂未连接，已进入离线队列');
    expect(aiChatPopupResultMessage({ ok: false, detail: '真实失败原因' }, 'selected', 5, 2)).toBe('真实失败原因');
  });
});
