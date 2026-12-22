import { t, tf } from './i18n';
import { withHardTimeout } from './timeout';
/**
 * 后台保存（右键菜单 / Alt+Shift+S / 离线队列同步）时的用户提示。
 *
 * 优先在目标网页右下角注入一个 Shadow DOM 隔离的轻提示；当页面不允许注入
 * （chrome://、扩展商店、PDF 查看器…）或注入抛异常时，回退到浏览器系统通知。
 * 任何情况下都不静默吞掉「软件未开 / 未配对 / 保存失败 / 保存成功」。
 */

export type NoticeKind = 'ok' | 'warn' | 'err' | 'info';

export interface Notice {
  kind: NoticeKind;
  title: string;
  sub?: string;
  /** true 时一直停留，直到被下一条提示覆盖 */
  sticky?: boolean;
}

export type NotifyMode = 'toast' | 'system' | 'none';

export interface NotifyResult {
  mode: NotifyMode;
  /** 注入/系统通知失败时的原始原因，仅用于日志 */
  error?: string;
}

export interface BadgeState {
  text: string;
  color: string;
}

export const TOAST_HOST_ID = 'fullfold-capture-toast-host';
const NOTIFICATION_ID = 'fullfold-capture-status';
/** 页内注入不得卡住调用方（如保存回包）：脚本阻塞时短超时后降级系统通知。 */
const NOTIFY_INJECT_TIMEOUT_MS = 3_000;
const NOTIFY_CLEAR_TIMEOUT_MS = 1_000;
const NOTIFY_CREATE_TIMEOUT_MS = 2_000;

/* ------------------------------------------------------------------ */
/* 文案：统一在这里生成，页面内 Toast 与系统通知共用                     */
/* ------------------------------------------------------------------ */

export function savingNotice(sub = t('正在提取正文并本地化配图，请稍候片刻。')): Notice {
  return { kind: 'info', title: t('正在保存到 Fullfold…'), sub, sticky: true };
}

/** 桌面端未打开 / 连接中断 → 暂存离线队列。必须是警告态，绝不能伪装成成功。 */
export function offlineQueuedNotice(count: number): Notice {
  const pressure =
    count >= 18 ? t(' 队列快满了，请尽快打开软件同步；满后最旧的记录会移到失败列表。') : '';
  return {
    kind: 'warn',
    title: t('Fullfold 桌面端未打开'),
    sub: tf('已先暂存到离线队列（共 {0} 条，队列上限 20 条），打开桌面软件后会自动同步入库。{1}', count, pressure),
  };
}

export function unpairedNotice(): Notice {
  return {
    kind: 'warn',
    title: t('插件尚未与桌面端配对'),
    sub: t('点击浏览器工具栏的 Fullfold 图标，点「请求连接桌面端」并在桌面端顶部允许（或输入 6 位配对码）后再保存。'),
  };
}

export function captureSuccessNotice(title: string, detail: string): Notice {
  return { kind: 'ok', title, sub: detail };
}

export function captureFailureNotice(reason: string): Notice {
  return { kind: 'err', title: t('保存失败'), sub: reason };
}

/** 工具栏小角标：只有真正成功才给绿色 ✓。 */
export function noticeBadge(kind: NoticeKind): BadgeState {
  switch (kind) {
    case 'ok':
      return { text: '✓', color: '#2E7D32' };
    case 'warn':
      return { text: '!', color: '#D97706' };
    case 'err':
      return { text: '!', color: '#E5484D' };
    default:
      return { text: '…', color: '#2F7CF6' };
  }
}

/* ------------------------------------------------------------------ */
/* 页内悬浮轻提示（会被 executeScript 序列化后注入页面，必须自包含）     */
/* ------------------------------------------------------------------ */

interface ToastPayload {
  kind: string;
  title: string;
  sub?: string;
  sticky?: boolean;
  /** 关闭按钮的无障碍文案（调用方已翻译，避免注入函数引用模块作用域的 t）。 */
  closeLabel?: string;
}

/**
 * 注意：本函数由 chrome.scripting.executeScript 序列化注入页面执行，
 * 函数体内只能引用全局对象与参数，不能引用模块作用域的任何运行时变量。
 */
export function showInPageToast(payload: ToastPayload): void {
  const hostId = 'fullfold-capture-toast-host';
  const kind = payload && payload.kind ? String(payload.kind) : 'info';
  const duration = payload && payload.sticky ? 0 : kind === 'ok' ? 3500 : 6000;

  type ToastHost = HTMLElement & { __ffToastTimer?: number; __ffRemoveTimer?: number };
  const existing = document.getElementById(hostId) as ToastHost | null;
  if (existing) {
    if (existing.__ffToastTimer) {
      window.clearTimeout(existing.__ffToastTimer);
      existing.__ffToastTimer = undefined;
    }
    // 复用同一宿主时取消上一条的淡出定时器，避免新提示被误删。
    if (existing.__ffRemoveTimer) {
      window.clearTimeout(existing.__ffRemoveTimer);
      existing.__ffRemoveTimer = undefined;
    }
  }

  let host = existing;
  if (!host) {
    host = document.createElement('div') as ToastHost;
    host.id = hostId;
    host.setAttribute('data-fullfold', 'capture-toast');
    host.style.cssText =
      'all: initial; position: fixed; right: 20px; bottom: 20px; z-index: 2147483000; pointer-events: auto;';
    document.documentElement.appendChild(host);
  }

  const root = host.shadowRoot ?? host.attachShadow({ mode: 'open' });
  const dotIcon: Record<string, string> = { ok: '✓', warn: '!', err: '×', info: '…' };
  const dotKind = kind === 'ok' || kind === 'warn' || kind === 'err' ? kind : 'info';
  const closeLabel = String((payload && payload.closeLabel) || 'Close').replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');

  root.innerHTML =
    '<style>' +
    ':host{all:initial}' +
    '.ff-toast{' +
    '--ff-canvas:#FFFFFF;--ff-raised:#FFFFFF;--ff-text:#1D1D1F;--ff-text-2:#4E4E55;--ff-text-3:#82828A;' +
    '--ff-border:rgba(0,0,0,0.095);--ff-shadow:0 14px 36px rgba(0,0,0,0.16),0 2px 8px rgba(0,0,0,0.06);' +
    '--ff-ok:#10B981;--ff-ok-soft:rgba(16,185,129,0.12);' +
    '--ff-warn:#D97706;--ff-warn-soft:rgba(245,158,11,0.14);' +
    '--ff-danger:#E5484D;--ff-danger-soft:rgba(229,72,77,0.11);' +
    '--ff-accent:#2F7CF6;--ff-accent-soft:rgba(47,124,246,0.13);' +
    'display:flex;align-items:flex-start;gap:10px;width:332px;box-sizing:border-box;' +
    'padding:11px 13px;border-radius:12px;background:var(--ff-raised);border:1px solid var(--ff-border);' +
    'box-shadow:var(--ff-shadow);color:var(--ff-text);opacity:1;transform:translateY(0);' +
    'transition:opacity .22s ease,transform .22s ease;' +
    'font:12.5px/1.45 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;' +
    'letter-spacing:0;text-align:left;' +
    '}' +
    '.ff-toast.leaving{opacity:0;transform:translateY(6px)}' +
    '@media (prefers-color-scheme: dark){' +
    '.ff-toast{--ff-raised:#252528;--ff-text:#F5F5F7;--ff-text-2:#A6A6AD;--ff-text-3:#74747C;' +
    '--ff-border:rgba(255,255,255,0.13);--ff-shadow:0 18px 44px rgba(0,0,0,0.56),0 2px 10px rgba(0,0,0,0.34);' +
    '--ff-ok:#34D399;--ff-ok-soft:rgba(52,211,153,0.16);' +
    '--ff-warn:#FBBF24;--ff-warn-soft:rgba(251,191,36,0.16);' +
    '--ff-danger:#FF5A5F;--ff-danger-soft:rgba(255,90,95,0.16);' +
    '--ff-accent:#409CFF;--ff-accent-soft:rgba(64,156,255,0.18);' +
    '}' +
    '}' +
    '.ff-dot{flex:0 0 20px;width:20px;height:20px;border-radius:50%;margin-top:1px;' +
    'display:flex;align-items:center;justify-content:center;font-size:11px;font-weight:700;line-height:1}' +
    '.ff-dot.ok{background:var(--ff-ok-soft);color:var(--ff-ok)}' +
    '.ff-dot.warn{background:var(--ff-warn-soft);color:var(--ff-warn)}' +
    '.ff-dot.err{background:var(--ff-danger-soft);color:var(--ff-danger)}' +
    '.ff-dot.info{background:var(--ff-accent-soft);color:var(--ff-accent)}' +
    '.ff-body{flex:1;min-width:0}' +
    '.ff-title{font-weight:600;font-size:12.5px}' +
    '.ff-sub{margin-top:2px;font-size:11.5px;color:var(--ff-text-2);word-break:break-word}' +
    '.ff-close{border:0;background:transparent;color:var(--ff-text-3);cursor:pointer;font-size:14px;' +
    'line-height:1;padding:0 2px;font-family:inherit}' +
    '.ff-close:hover{color:var(--ff-text)}' +
    '</style>' +
    '<div class="ff-toast" role="status" aria-live="polite">' +
    '<span class="ff-dot ' +
    dotKind +
    '">' +
    (dotIcon[kind] ?? dotIcon.info) +
    '</span>' +
    '<div class="ff-body"><div class="ff-title"></div><div class="ff-sub"></div></div>' +
    '<button type="button" class="ff-close" aria-label="' +
    closeLabel +
    '">×</button>' +
    '</div>';

  const toast = root.querySelector('.ff-toast');
  const titleNode = root.querySelector('.ff-title');
  const subNode = root.querySelector('.ff-sub');
  if (titleNode) titleNode.textContent = payload && payload.title ? payload.title : 'Fullfold';
  if (subNode) {
    subNode.textContent = payload && payload.sub ? payload.sub : '';
    if (!payload || !payload.sub) (subNode as HTMLElement).style.display = 'none';
  }

  const remove = (): void => {
    if (!host) return;
    if (host.__ffRemoveTimer) window.clearTimeout(host.__ffRemoveTimer);
    toast?.classList.add('leaving');
    host.__ffRemoveTimer = window.setTimeout(() => host?.remove(), 240);
  };

  root.querySelector('.ff-close')?.addEventListener('click', remove);
  if (duration > 0) host.__ffToastTimer = window.setTimeout(remove, duration);
}

/* ------------------------------------------------------------------ */
/* 运行时依赖（显式类型，便于单元测试替换 globalThis.chrome）            */
/* ------------------------------------------------------------------ */

interface ToastChrome {
  scripting?: {
    executeScript: (opts: {
      target: { tabId: number };
      func: (payload: ToastPayload) => void;
      args?: unknown[];
    }) => Promise<Array<{ result?: unknown }>>;
  };
  tabs?: {
    query: (query: Record<string, unknown>) => Promise<Array<{ id?: number; url?: string }>>;
  };
  notifications?: {
    create: (id: string, options: Record<string, unknown>) => Promise<string> | void;
    clear?: (id: string) => Promise<boolean> | void;
  };
  runtime?: { getURL?: (path: string) => string };
}

function api(): ToastChrome | null {
  return (globalThis as unknown as { chrome?: ToastChrome }).chrome ?? null;
}

async function activeHttpTabId(): Promise<number | null> {
  const chromeApi = api();
  if (!chromeApi?.tabs?.query) return null;
  try {
    const tabs = await chromeApi.tabs.query({ active: true, lastFocusedWindow: true });
    for (const tab of tabs) {
      if (typeof tab.id === 'number' && /^https?:\/\//i.test(tab.url ?? '')) return tab.id;
    }
  } catch {
    /* 忽略查询失败，走系统通知 */
  }
  return null;
}

async function systemNotify(notice: Notice): Promise<boolean> {
  const chromeApi = api();
  const notifications = chromeApi?.notifications;
  if (!notifications?.create) return false;
  try {
    const icon = chromeApi?.runtime?.getURL ? chromeApi.runtime.getURL('icons/128.png') : 'icons/128.png';
    if (notifications.clear) {
      try {
        await withHardTimeout(
          () => Promise.resolve(notifications.clear!(NOTIFICATION_ID)),
          NOTIFY_CLEAR_TIMEOUT_MS,
        );
      } catch {
        /* 清除旧通知失败不影响新建 */
      }
    }
    const created = await withHardTimeout(
      () =>
        Promise.resolve(
          notifications.create(NOTIFICATION_ID, {
            type: 'basic',
            iconUrl: icon,
            title: notice.title,
            message: notice.sub ?? notice.title,
            isClickable: false,
          }),
        ),
      NOTIFY_CREATE_TIMEOUT_MS,
    );
    return !created.timedOut;
  } catch {
    return false;
  }
}

/**
 * 给用户一条可见的保存反馈：能注入就网页内 Toast，否则系统通知。
 * `tabId` 传 null 表示明确没有可注入的页面；不传则自动找当前 http/https 标签页。
 */
export async function notifyCapture(
  notice: Notice,
  options: { tabId?: number | null; forceSystem?: boolean } = {},
): Promise<NotifyResult> {
  const chromeApi = api();
  const tabId = options.tabId !== undefined ? options.tabId : await activeHttpTabId();
  const scripting = chromeApi?.scripting;

  if (!options.forceSystem && tabId != null && scripting?.executeScript) {
    let injectError: string | undefined;
    try {
      const injected = await withHardTimeout(
        () =>
          scripting.executeScript({
            target: { tabId },
            func: showInPageToast,
            args: [
              {
                kind: notice.kind,
                title: notice.title,
                sub: notice.sub,
                sticky: notice.sticky,
                closeLabel: t('关闭'),
              },
            ],
          }),
        NOTIFY_INJECT_TIMEOUT_MS,
      );
      if (!injected.timedOut && Array.isArray(injected.value) && injected.value.length > 0) {
        return { mode: 'toast' };
      }
      if (injected.timedOut) injectError = 'toast inject timeout';
    } catch (error) {
      injectError = error instanceof Error ? error.message : String(error);
    }
    if (await systemNotify(notice)) {
      return injectError ? { mode: 'system', error: injectError } : { mode: 'system' };
    }
    return injectError ? { mode: 'none', error: injectError } : { mode: 'none' };
  }

  if (await systemNotify(notice)) return { mode: 'system' };
  return { mode: 'none' };
}
