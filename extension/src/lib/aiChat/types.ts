/**
 * AI 对话归档的共享数据模型（与核心 `crates/core/src/chat.rs` 的 serde 字段一一对应）。
 *
 * 真相源：
 * - 结构化块（`ChatArchive.rounds[].answer[]`）是阅读器排版的唯一依据；
 * - `renderChatMarkdown` 产出稳定 Markdown，供搜索/导出与高亮锚点使用，核心端同样可重渲染。
 */

/** 首批原生适配的 9 个 AI 对话站点。 */
export type AiChatSiteId =
  | 'chatgpt'
  | 'claude'
  | 'gemini'
  | 'deepseek'
  | 'doubao'
  | 'kimi'
  | 'grok'
  | 'perplexity'
  | 'qwen';

/** 回答内的结构化块类型。 */
export type ChatBlockKind =
  | 'paragraph'
  | 'code'
  | 'formula'
  | 'table'
  | 'quote'
  | 'source'
  | 'thinking'
  | 'image';

export interface ChatBlock {
  kind: ChatBlockKind;
  /** 段落/公式/表格/引用/思考正文；代码块为源码；来源为标题或 URL。 */
  text: string;
  /** 代码块语言标识（如 rust / python）；未知时省略。 */
  lang?: string;
  /** 思考过程默认折叠：`true` 表示阅读器默认收起。 */
  collapsed?: boolean;
  /** 图片原始地址（http(s) / blob: / data:）。 */
  url?: string;
  /** 本地落盘后的相对路径（如 `files/xxx.png`），核心捕获成功后回填。 */
  local_path?: string;
  /** AI 生成提示词（Prompt），单图收藏时写入图库备注/元信息。 */
  prompt?: string;
  /** 图片替代文本。 */
  alt?: string;
  width?: number;
  height?: number;
  /** 来源链接标题。 */
  title?: string;
}

export interface ChatRound {
  /** 全局轮次序号（0 起，同一对话内稳定）。 */
  index: number;
  /** 用户提问（纯文本 / 轻量 Markdown）。 */
  question: string;
  /** AI 回答结构化块。 */
  answer: ChatBlock[];
}

/** 保存范围：整场（可续存）/ 勾选多轮 / 单轮问答 / 仅回答 / 划选片段。 */
export type ChatSaveScope = 'whole' | 'selected' | 'round' | 'answer' | 'clip';

export interface ChatArchive {
  platform: AiChatSiteId;
  platform_label: string;
  model?: string | null;
  title: string;
  /** 规范化对话原链接（同一对话续存的匹配键）。 */
  source_url: string;
  scope: ChatSaveScope;
  rounds: ChatRound[];
  /** `clip` 范围下的选中片段文本。 */
  clip?: string;
  /** 首个捕获时间（ISO8601）。 */
  captured_at: string;
  /** 最近一次写入时间（ISO8601）。 */
  updated_at: string;
}

/** 站点内单轮预览（Popup 勾选列表使用）。 */
export interface ChatRoundPreview {
  index: number;
  question: string;
  answer: string;
  hasImage: boolean;
  hasCode: boolean;
  hasTable: boolean;
  hasThinking: boolean;
}

/** 页内探测结果：Popup 与页内含状态按钮共用。 */
export interface ChatProbe {
  site: AiChatSiteId;
  siteLabel: string;
  title: string;
  url: string;
  model: string | null;
  rounds: ChatRoundPreview[];
  imageCount: number;
  /** 弹窗探测时页面当前划选的片段文本（「仅选当前片段」用）。 */
  selection?: string;
}
