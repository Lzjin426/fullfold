/**
 * 9 个 AI 对话站点的适配器注册表（唯一真相源）。
 *
 * 适配器只声明选择器与 URL 规则；抽取/渲染/续存由 `extract.ts` / `render.ts` 共用。
 * 站点改版导致选择器全部落空时，`extract.ts` 会退回通用结构启发式，绝不静默丢内容。
 */
import type { AiChatSiteId } from './types';

export interface AiChatSiteConfig {
  id: AiChatSiteId;
  label: string;
  /** 对话 URL 匹配（只认对话页，不认首页/设置页）。 */
  matchUrl(url: string): boolean;
  /** 同对话 URL 规范化：去掉 query/hash/尾斜杠与站内视图参数。 */
  normalizeUrl(url: URL): string;
  /** 标题选择器（按优先级）。 */
  titleSelectors: string[];
  /** 页面可见模型名选择器。 */
  modelSelectors: string[];
  /** 用户消息 / AI 回答消息容器选择器（按优先级）。 */
  userSelectors: string[];
  assistantSelectors: string[];
  /** 回答正文根容器（缺省取消息容器自身）。 */
  answerRootSelectors?: string[];
  /** 思考过程块选择器（除通用 `details` 外）。 */
  thinkingSelectors?: string[];
  /** 模型名兜底属性（如根节点 `data-model`）。 */
  modelAttrSelectors?: string[];
}

function hostIs(url: URL, ...hosts: string[]): boolean {
  const host = url.hostname.toLowerCase().replace(/^www\./, '');
  return hosts.some((h) => host === h || host.endsWith(`.${h}`));
}

function stripTrailingSlash(pathname: string): string {
  if (pathname.length > 1 && pathname.endsWith('/')) return pathname.replace(/\/+$/, '');
  return pathname;
}

/** 通用清理：保留站点路径，丢弃查询串中的追踪参数与 hash。 */
function canonicalNoQuery(url: URL): string {
  return `${url.protocol}//${url.host}${stripTrailingSlash(url.pathname)}`;
}

const CHATGPT_ID_RE = /\/c\/([A-Za-z0-9-]+)/;
const CHATGPT_SHARE_RE = /\/share\/([A-Za-z0-9-]+)/;
const DEEPSEEK_ID_RE = /\/a\/chat\/s\/([A-Za-z0-9_-]+)/;
const DEEPSEEK_SHARE_RE = /\/share\/([A-Za-z0-9_-]+)/;

export const AI_CHAT_SITE_CONFIGS: readonly AiChatSiteConfig[] = [
  {
    id: 'chatgpt',
    label: 'ChatGPT',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return (
        !!u &&
        hostIs(u, 'chatgpt.com', 'chat.openai.com') &&
        (CHATGPT_ID_RE.test(u.pathname) || CHATGPT_SHARE_RE.test(u.pathname))
      );
    },
    // 登录对话 `/c/<id>` 与公开分享 `/share/<id>` 各自归一、永不互相合并：
    // 两者 ID 体系不同，没有同一对话的身份依据。
    normalizeUrl: (u) => {
      const m = CHATGPT_ID_RE.exec(u.pathname);
      if (m) return `${u.protocol}//${u.host}/c/${m[1]}`;
      const share = CHATGPT_SHARE_RE.exec(u.pathname);
      if (share) return `${u.protocol}//${u.host}/share/${share[1]}`;
      return canonicalNoQuery(u);
    },
    titleSelectors: ['[data-testid="conversation-title"]', 'header h1', 'title'],
    modelSelectors: [
      '[data-testid="model-switcher-dropdown-button"]',
      '[data-testid="model-switcher"]',
      'button[aria-label*="模型"]',
      'button[aria-label*="model"]',
    ],
    // 2026-12 实站对话转录改为 `ol[data-conversation-transcript] > li[data-message-role]`，
    // 旧 `[data-message-author-role]` 保留兼容历史页面与夹具。
    userSelectors: [
      '[data-message-role="user"]',
      '[data-message-author-role="user"]',
      '[data-role="user"]',
    ],
    assistantSelectors: [
      '[data-message-role="assistant"]',
      '[data-message-author-role="assistant"]',
    ],
    answerRootSelectors: ['.markdown', '[data-message-author-role="assistant"]'],
    thinkingSelectors: [
      '[data-cot]',
      '[data-testid*="thinking"]',
      '[data-testid*="reasoning"]',
      '.thought-block',
    ],
    modelAttrSelectors: ['[data-model]'],
  },
  {
    id: 'deepseek',
    label: 'DeepSeek',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return (
        !!u &&
        hostIs(u, 'chat.deepseek.com') &&
        (DEEPSEEK_ID_RE.test(u.pathname) ||
          DEEPSEEK_SHARE_RE.test(u.pathname) ||
          u.pathname.startsWith('/a/chat'))
      );
    },
    // 登录对话 `/a/chat/s/<id>` 与公开分享 `/share/<id>` 同样保持独立身份。
    normalizeUrl: (u) => {
      const m = DEEPSEEK_ID_RE.exec(u.pathname);
      if (m) return `${u.protocol}//${u.host}/a/chat/s/${m[1]}`;
      const share = DEEPSEEK_SHARE_RE.exec(u.pathname);
      if (share) return `${u.protocol}//${u.host}/share/${share[1]}`;
      return canonicalNoQuery(u);
    },
    titleSelectors: ['.ds-chat-title', '[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: [
      '.ds-model-label',
      '[data-testid="model-selector"]',
      'button[aria-label*="模型"]',
      'button[aria-label*="model"]',
    ],
    // 2026-12 实站消息 `.ds-message` 不再带 data-role：用户消息无 `.ds-markdown`，
    // 助手消息含 `.ds-markdown.ds-assistant-message-main-content`。用 `:has` 区分并保留旧选择器。
    userSelectors: [
      '.ds-message:not([data-role]):not(:has(.ds-assistant-message-main-content))',
      '.ds-message[data-role="user"]',
      '[data-role="user"]',
      '[data-message-author-role="user"]',
    ],
    assistantSelectors: [
      '.ds-message:has(.ds-assistant-message-main-content)',
      '.ds-message[data-role="assistant"]',
      '[data-role="assistant"]',
      '[data-message-author-role="assistant"]',
    ],
    answerRootSelectors: ['.ds-markdown.ds-assistant-message-main-content', '.ds-markdown', '.markdown'],
    thinkingSelectors: ['.ds-think-content', '.ds-think', '[data-thinking]', '.thinking-block'],
    modelAttrSelectors: ['[data-model]'],
  },
  {
    id: 'claude',
    label: 'Claude',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return !!u && hostIs(u, 'claude.ai') && /^\/chat\//.test(u.pathname);
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: ['[data-testid="model-selector-dropdown"]', 'button[aria-label*="model"]', 'button[data-testid*="model"]'],
    userSelectors: ['[data-testid="user-message"]', '[data-message-author-role="user"]'],
    assistantSelectors: ['[data-testid="assistant-message"]', '.font-claude-message', '[data-message-author-role="assistant"]'],
    answerRootSelectors: ['.font-claude-message', '.prose', '.markdown'],
    thinkingSelectors: ['.thinking-block', '[data-testid="thinking-block"]'],
  },
  {
    id: 'gemini',
    label: 'Gemini',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return !!u && hostIs(u, 'gemini.google.com') && /^\/app\//.test(u.pathname);
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['.conversation-title', '[data-test-id="conversation-title"]', 'title'],
    modelSelectors: ['.model-selector', '[data-test-id="model-selector"]', 'button[aria-label*="model"]'],
    userSelectors: ['user-query', '[data-message-author-role="user"]'],
    assistantSelectors: ['model-response', '[data-message-author-role="assistant"]'],
    answerRootSelectors: ['.response-content', 'message-content', '.markdown'],
    thinkingSelectors: ['model-thoughts', '.thoughts-block'],
  },
  {
    id: 'doubao',
    label: '豆包',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return !!u && hostIs(u, 'doubao.com') && /^\/chat\//.test(u.pathname);
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['.chat-title', '[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: ['.model-name', '[data-testid="model-name"]', 'button[aria-label*="模型"]'],
    userSelectors: ['[data-testid="send_message"]', '[data-role="user"]', '.user-message'],
    assistantSelectors: ['[data-testid="receive_message"]', '[data-role="assistant"]', '.assistant-message'],
    answerRootSelectors: ['.markdown-body', '.markdown'],
    thinkingSelectors: ['.thinking', '[data-testid="thinking"]'],
  },
  {
    id: 'kimi',
    label: 'Kimi',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return !!u && hostIs(u, 'kimi.com', 'kimi.moonshot.cn') && /^\/chat\//.test(u.pathname);
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['.chat-title', '[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: ['.model-name', '[data-testid="model-selector"]', 'button[aria-label*="模型"]'],
    userSelectors: ['.segment-user', '[data-role="user"]', '.user-message'],
    assistantSelectors: ['.segment-assistant', '[data-role="assistant"]', '.assistant-message'],
    answerRootSelectors: ['.markdown', '.segment-content'],
    thinkingSelectors: ['.thinking-block', '.segment-think'],
  },
  {
    id: 'grok',
    label: 'Grok',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      if (!u) return false;
      if (hostIs(u, 'grok.com') && /^\/(?:c|chat)\//.test(u.pathname)) return true;
      return hostIs(u, 'x.com') && /^\/i\/grok/.test(u.pathname);
    },
    // x.com Grok 的会话标识在查询串 `?conversation=<id>` 或路径 `/i/grok/<id>`：
    // 必须保留会话 ID，否则不同会话会归一成同一地址而互相吞并（与核心 normalize_source_url 同口径）。
    normalizeUrl: (u) => {
      const host = u.hostname.toLowerCase().replace(/^www\./, '');
      if ((host === 'x.com' || host === 'twitter.com') && (u.pathname === '/i/grok' || u.pathname.startsWith('/i/grok/'))) {
        const segment = u.pathname.replace(/^\/i\/grok\/?/, '').replace(/\/+$/, '').trim();
        const conversation = segment || (u.searchParams.get('conversation') ?? '').trim();
        return conversation ? `${u.protocol}//${u.host}/i/grok/${conversation}` : `${u.protocol}//${u.host}/i/grok`;
      }
      return canonicalNoQuery(u);
    },
    titleSelectors: ['[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: ['[data-testid="model-selector"]', 'button[aria-label*="model"]'],
    userSelectors: ['[data-testid="user-message"]', '[data-role="user"]', '.user-message'],
    assistantSelectors: ['[data-testid="assistant-message"]', '[data-testid="message-bubble"]', '[data-role="assistant"]'],
    answerRootSelectors: ['.markdown', '.prose'],
    thinkingSelectors: ['.thinking-block', '[data-testid="thinking"]'],
  },
  {
    id: 'perplexity',
    label: 'Perplexity',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      return !!u && hostIs(u, 'perplexity.ai') && /^\/(?:search|page)\//.test(u.pathname);
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['[data-testid="thread-title"]', 'header h1', 'title'],
    modelSelectors: ['[data-testid="model-selector"]', '.model-label'],
    userSelectors: ['[data-testid="user-message"]', '[data-role="user"]'],
    assistantSelectors: ['[data-testid="answer"]', '[data-role="assistant"]', '.prose'],
    answerRootSelectors: ['.prose', '[data-testid="answer"]'],
    thinkingSelectors: ['.thinking-block', '[data-testid="thinking"]'],
  },
  {
    id: 'qwen',
    label: '通义千问',
    matchUrl: (raw) => {
      const u = safeUrl(raw);
      if (!u) return false;
      return (
        (hostIs(u, 'chat.qwen.ai') && /^\/c\//.test(u.pathname)) ||
        (hostIs(u, 'tongyi.aliyun.com') && /^\/qianwen\//.test(u.pathname))
      );
    },
    normalizeUrl: (u) => canonicalNoQuery(u),
    titleSelectors: ['.chat-title', '[data-testid="chat-title"]', 'header h1', 'title'],
    modelSelectors: ['.model-name', '[data-testid="model-selector"]', 'button[aria-label*="模型"]'],
    userSelectors: ['[data-role="user"]', '.user-message', '[data-message-author-role="user"]'],
    assistantSelectors: ['[data-role="assistant"]', '.assistant-message', '[data-message-author-role="assistant"]'],
    answerRootSelectors: ['.markdown', '.answer-content'],
    thinkingSelectors: ['.thinking-block', '.qwen-think'],
  },
];

export const AI_CHAT_SITE_IDS: readonly AiChatSiteId[] = AI_CHAT_SITE_CONFIGS.map((s) => s.id);

function safeUrl(raw: string): URL | null {
  try {
    return new URL(raw);
  } catch {
    return null;
  }
}

export function aiChatSiteConfig(id: AiChatSiteId): AiChatSiteConfig {
  const found = AI_CHAT_SITE_CONFIGS.find((s) => s.id === id);
  if (!found) throw new Error(`unknown ai chat site: ${id}`);
  return found;
}

/** 按 URL 识别 AI 对话站点；非对话页（首页/设置/搜索）返回 null。 */
export function detectAiChatSite(raw: string): AiChatSiteConfig | null {
  for (const site of AI_CHAT_SITE_CONFIGS) {
    try {
      if (site.matchUrl(raw)) return site;
    } catch {
      // 畸形 URL 跳过，不影响其余站点。
    }
  }
  return null;
}

/** 规范化对话 URL：同一对话无论带何种 query/hash/尾斜杠都归一到同一字符串。 */
export function normalizeAiChatUrl(raw: string): string {
  const site = detectAiChatSite(raw);
  const u = safeUrl(raw);
  if (!u) return raw.trim();
  if (site) {
    try {
      return site.normalizeUrl(u);
    } catch {
      // 回退通用清理。
    }
  }
  return canonicalNoQuery(u);
}

/** 站点页内开关的存储键（默认开启；与既有 contentSettings 模式一致）。 */
export const AI_CHAT_MASTER_KEY = 'Fullfold.aiChatEnabled';
export function aiChatSiteEnabledKey(site: AiChatSiteId): string {
  return `Fullfold.aiChat.${site}Enabled`;
}
export const AI_CHAT_SETTING_KEYS: readonly string[] = [
  AI_CHAT_MASTER_KEY,
  ...AI_CHAT_SITE_IDS.map(aiChatSiteEnabledKey),
];

export function aiChatEnabledFrom(raw: Record<string, unknown>, site: AiChatSiteId): boolean {
  return raw[AI_CHAT_MASTER_KEY] !== false && raw[aiChatSiteEnabledKey(site)] !== false;
}
