/**
 * Content script 的 Shadow DOM 外壳与轻提示工具。
 * 所有页面内浮层都挂载在独立 Shadow Root 里，页面样式无法串入，退出后零残留。
 */
import { t } from '../lib/i18n';
import { CONTENT_CSS } from './styles';
import { BRAND_ICON_DATA_URL, installBrandIconFallback } from './brandIcon';

const HOST_ID = 'fullfold-content-root';

export interface ShadowRootHandle {
  host: HTMLDivElement;
  container: HTMLDivElement;
  shadow: ShadowRoot;
}

let cached: ShadowRootHandle | null = null;

function syncShadowStyle(shadow: ShadowRoot): void {
  const style = shadow.querySelector('style');
  if (style) style.textContent = CONTENT_CSS;
  else shadow.prepend(Object.assign(document.createElement('style'), { textContent: CONTENT_CSS }));
}

export function ensureShadowRoot(): ShadowRootHandle {
  if (cached && cached.host.isConnected) {
    cached.host.style.visibility = '';
    syncShadowStyle(cached.shadow);
    return cached;
  }
  const existing = document.getElementById(HOST_ID) as HTMLDivElement | null;
  if (existing?.shadowRoot) {
    const container = existing.shadowRoot.querySelector<HTMLDivElement>('.ff-fixed-layer');
    if (container) {
      // 扩展更新/重新注入后复用旧 host 时，补回最新样式并清除可能残留的隐藏状态与旧浮层。
      existing.style.visibility = '';
      syncShadowStyle(existing.shadowRoot);
      cached = { host: existing, container, shadow: existing.shadowRoot };
      return cached;
    }
    existing.remove();
  }
  const host = document.createElement('div');
  host.id = HOST_ID;
  host.style.cssText =
    'all: initial; position: fixed; inset: 0; width: 0; height: 0; pointer-events: none; z-index: 2147483647;';
  const shadow = host.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = CONTENT_CSS;
  const container = document.createElement('div');
  container.className = 'ff-fixed-layer';
  shadow.append(style, container);
  const parent = document.documentElement || document.body;
  parent.append(host);
  cached = { host, container, shadow };
  return cached;
}

/** 清掉旧内容脚本/上一轮遗留的全部浮层，避免新旧遮罩、提示或接收区叠在一起。 */
export function resetShadowUiContainer(container: HTMLElement): void {
  for (const node of Array.from(container.children)) node.remove();
}

/** 浮层全部关闭后移除空 Shadow host，页面上不留任何残余节点。 */
export function removeEmptyShadowUi(): void {
  if (!cached) return;
  if (cached.container.childElementCount > 0) return;
  if (activeToast) return;
  if (cached.host.isConnected) cached.host.remove();
  cached = null;
}

/** 用官方 Fullfold 应用图标；内联为 data URL，不依赖 chrome-extension 资源与扩展上下文。 */
export function createBrandIcon(size = 22): HTMLImageElement {
  const img = document.createElement('img');
  img.className = 'ff-brand-icon';
  img.alt = 'Fullfold';
  img.width = size;
  img.height = size;
  img.draggable = false;
  img.src = BRAND_ICON_DATA_URL;
  installBrandIconFallback(img);
  return img;
}

export interface ToastOptions {
  /** 在鼠标/图片附近浮出；缺省底部居中。 */
  anchor?: { x: number; y: number };
  durationMs?: number;
  error?: boolean;
  /** 错误/长提示提供可点击关闭按钮（页内一键按钮失败与超时复用）。 */
  closable?: boolean;
}

export interface ToastHandle {
  el: HTMLDivElement;
  update: (message: string, opts?: { error?: boolean; durationMs?: number }) => void;
  close: () => void;
}

let activeToast: ToastHandle | null = null;

export function showToast(message: string, options: ToastOptions = {}): ToastHandle {
  activeToast?.close();
  const { container } = ensureShadowRoot();
  const el = document.createElement('div');
  el.className = 'ff-toast';
  el.setAttribute('role', 'status');
  const icon = createBrandIcon(18);
  const text = document.createElement('span');
  text.textContent = message;
  el.append(icon, text);

  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

  const handle: ToastHandle = {
    el,
    update(next, opts = {}) {
      if (closed) return;
      text.textContent = next;
      el.classList.toggle('error', Boolean(opts.error ?? options.error));
      if (timer !== undefined) clearTimeout(timer);
      const duration = opts.durationMs ?? options.durationMs ?? 2200;
      if (duration > 0) {
        timer = setTimeout(() => handle.close(), duration);
      }
    },
    close() {
      if (closed) return;
      closed = true;
      if (timer !== undefined) clearTimeout(timer);
      el.classList.remove('shown');
      if (activeToast === handle) activeToast = null;
      setTimeout(() => {
        el.remove();
        removeEmptyShadowUi();
      }, 220);
    },
  };

  if (options.closable) {
    el.classList.add('closable');
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'ff-toast-close';
    close.setAttribute('aria-label', t('关闭'));
    close.textContent = '×';
    close.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
    });
    el.append(close);
  }
  container.append(el);

  const position = (anchor?: { x: number; y: number }): void => {
    if (anchor) {
      const width = el.offsetWidth || 200;
      const height = el.offsetHeight || 36;
      const left = Math.max(8, Math.min(anchor.x + 14, window.innerWidth - width - 8));
      const top = anchor.y > height + 28 ? anchor.y - height - 12 : anchor.y + 18;
      el.style.left = `${Math.round(left)}px`;
      el.style.top = `${Math.round(Math.max(8, Math.min(top, window.innerHeight - height - 8)))}px`;
    } else {
      el.style.left = '50%';
      el.style.top = `${Math.round(window.innerHeight - 72)}px`;
      el.style.transform = 'translateX(-50%)';
    }
  };

  position(options.anchor);
  requestAnimationFrame(() => {
    if (!closed) el.classList.add('shown');
  });
  el.classList.toggle('error', Boolean(options.error));
  activeToast = handle;
  const duration = options.durationMs ?? 2200;
  if (duration > 0) timer = setTimeout(() => handle.close(), duration);
  return handle;
}

export interface ProgressHandle {
  update: (message: string) => void;
  close: () => void;
}

export function showProgress(message: string): ProgressHandle {
  const { container } = ensureShadowRoot();
  const el = document.createElement('div');
  el.className = 'ff-toast-progress';
  el.setAttribute('role', 'status');
  const icon = createBrandIcon(18);
  const text = document.createElement('span');
  text.textContent = message;
  el.append(icon, text);
  container.append(el);
  return {
    update(next: string) {
      text.textContent = next;
    },
    close() {
      el.remove();
      removeEmptyShadowUi();
    },
  };
}

/** captureVisibleTab 前隐藏整个 Shadow UI，避免把进度条/遮罩截进图片。 */
export function setShadowUiVisible(visible: boolean): void {
  if (!cached) return;
  cached.host.style.visibility = visible ? '' : 'hidden';
}

/** 页面内保存结果 → 用户可读文案。 */
export function resultMessage(result: {
  ok?: boolean;
  outcome?: string;
  title?: string;
  detail?: string;
  message?: string;
}): string {
  if (result.ok && result.outcome === 'queued') return t('已暂存，打开 Fullfold 后自动存入');
  if (result.ok && result.outcome === 'exists') return t('已在库中');
  if (result.ok && (result.outcome === 'saved' || result.outcome === undefined)) return t('已存入 Fullfold');
  if (result.ok && result.outcome === 'unknown') return t('桌面端没有确认保存结果，请稍后重试。');
  return result.detail || result.message || t('保存失败，请重试');
}
