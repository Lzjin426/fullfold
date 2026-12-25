import { t } from './i18n';
/**
 * 右键菜单定义与安装：视频菜单只在桌面端广播 `capabilities.video_capture`
 * 时创建（旧桌面端 / 未启动时不显示）。
 */

import type { BridgeHealth } from './types';

export const MENU_SAVE_IMAGE = 'fullfold-save-image';
export const MENU_SAVE_ARTICLE = 'fullfold-save-article';
export const MENU_SAVE_VIDEO = 'fullfold-save-video';
/** AI 回答正文划选片段：右键「保存到 Fullfold」（仅 AI 对话站点显示）。 */
export const MENU_SAVE_SELECTION = 'fullfold-save-selection';

export type MenuContext = 'image' | 'page' | 'video' | 'selection';

export interface MenuSpec {
  id: string;
  title: string;
  /** chrome 要求非空元组；同时限定本项目只注册这四种场景。 */
  contexts: [MenuContext, ...MenuContext[]];
  /** 可选：只在指定站点 URL 模式显示（如 AI 对话划选片段）。 */
  documentUrlPatterns?: string[];
}

/** AI 对话站点（与 extension/src/lib/aiChat/sites.ts 的 9 站一致）。 */
export const AI_CHAT_MENU_PATTERNS = [
  'https://chatgpt.com/*',
  'https://chat.openai.com/*',
  'https://claude.ai/*',
  'https://gemini.google.com/*',
  'https://chat.deepseek.com/*',
  'https://www.doubao.com/*',
  'https://www.kimi.com/*',
  'https://kimi.moonshot.cn/*',
  'https://grok.com/*',
  'https://x.com/i/grok*',
  'https://www.perplexity.ai/*',
  'https://chat.qwen.ai/*',
  'https://tongyi.aliyun.com/*',
];

/** 菜单项集合；顺序即右键菜单里的展示顺序。 */
export function menuSpecs(_videoCapture: boolean): MenuSpec[] {
  return [
    { id: MENU_SAVE_IMAGE, title: t('保存原图到 Fullfold'), contexts: ['image'] },
    { id: MENU_SAVE_ARTICLE, title: t('存入 Fullfold（剪藏网页）'), contexts: ['page', 'video'] },
    { id: MENU_SAVE_SELECTION, title: t('保存到 Fullfold'), contexts: ['selection'], documentUrlPatterns: AI_CHAT_MENU_PATTERNS },
  ];
}

/** 桌面端是否声明支持视频捕获；缺字段一律视为不支持。 */
export function videoCaptureEnabled(health: BridgeHealth | null | undefined): boolean {
  return health?.capabilities?.video_capture === true;
}

/** 菜单安装需要的最小 chrome 面；独立成类型便于单测替换。 */
export interface MenusChrome {
  removeAll: (callback: () => void) => void;
  create: (spec: MenuSpec) => void;
}

export type MenuProbe =
  | { ok: true; health: BridgeHealth }
  | { ok: false };

/**
 * 先探测桌面端能力位，再串行重建全部菜单；返回是否创建了视频菜单。
 * 探测失败按不支持处理（只保留存图 / 存文章）。
 */
export async function installMenus(
  chromeApi: MenusChrome,
  probe: () => Promise<MenuProbe>,
): Promise<boolean> {
  let videoCapture = false;
  try {
    const result = await probe();
    videoCapture = result.ok && videoCaptureEnabled(result.health);
  } catch {
    videoCapture = false;
  }
  const specs = menuSpecs(videoCapture);
  await new Promise<void>((resolve) => {
    chromeApi.removeAll(() => {
      for (const spec of specs) chromeApi.create(spec);
      resolve();
    });
  });
  return videoCapture;
}
