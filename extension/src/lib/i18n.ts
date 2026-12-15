/**
 * 扩展中英文国际化（简体中文 zh / English en）。
 *
 * - 语言来源：弹窗链接 `?lang=en|zh` 可显式覆盖（便于真机截图与测试）；否则读取
 *   `chrome.i18n.getUILanguage()`（以 zh 开头 → 简体中文，其余 → English）；
 *   测试/无 chrome 环境回退简体中文，保证既有行为零回归。
 * - 文案唯一真相源是 MV3 标准 `public/_locales/{zh_CN,en}/messages.json`，manifest 的
 *   `__MSG_*__` 与运行时 `t()`/`tf()` 共用同一份消息表。
 * - 源文案（简体中文）作为调用键，英文缺失时回退中文源文案。
 */
import zhMessages from '../../public/_locales/zh_CN/messages.json';
import enMessages from '../../public/_locales/en/messages.json';

type MessageTable = Record<string, { message: string; description?: string }>;

const ZH = zhMessages as unknown as MessageTable;
const EN = enMessages as unknown as MessageTable;

export type Lang = 'zh' | 'en';

let resolved: Lang | null = null;
let zhToKey: Map<string, string> | null = null;

/** 解析当前生效语言（每次加载只探测一次）。 */
export function detectLang(): Lang {
  try {
    if (typeof location !== 'undefined') {
      const override = new URLSearchParams(location.search).get('lang');
      if (override) return override.toLowerCase().startsWith('zh') ? 'zh' : 'en';
    }
  } catch {
    // 非浏览器上下文忽略
  }
  try {
    if (typeof chrome !== 'undefined' && chrome?.i18n?.getUILanguage) {
      const raw = chrome.i18n.getUILanguage();
      if (raw) return raw.toLowerCase().startsWith('zh') ? 'zh' : 'en';
    }
  } catch {
    // 扩展 API 不可用时回退中文
  }
  return 'zh';
}

/** 当前语言。 */
export function currentLang(): Lang {
  if (resolved === null) resolved = detectLang();
  return resolved;
}

/** 显式锁定语言（测试或偏好切换用）。 */
export function setLang(lang: Lang): void {
  resolved = lang;
}

function reverseIndex(): Map<string, string> {
  if (zhToKey) return zhToKey;
  const map = new Map<string, string>();
  for (const [key, entry] of Object.entries(ZH)) {
    if (!map.has(entry.message)) map.set(entry.message, key);
  }
  zhToKey = map;
  return map;
}

/** 翻译一条静态源文案；缺失时回退源文案。 */
export function t(source: string): string {
  if (currentLang() === 'zh') return source;
  const key = reverseIndex().get(source);
  if (!key) return source;
  const translated = EN[key]?.message;
  return translated && translated.trim().length > 0 ? translated : source;
}

/** 翻译带 `{0}` / `{1}` 占位符的模板并替换参数。 */
export function tf(source: string, ...args: Array<string | number | undefined | null>): string {
  const template = t(source);
  return template.replace(/\{(\d+)\}/g, (_match, index: string) => {
    const value = args[Number(index)];
    return value === undefined || value === null ? '' : String(value);
  });
}

/** 翻译并格式化一条消息，供单元测试检查对齐（内部使用）。 */
export function messageKeys(): { zh: string[]; en: string[] } {
  return { zh: Object.keys(ZH), en: Object.keys(EN) };
}
