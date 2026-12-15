/**
 * Content script 的 Shadow DOM 外壳与轻提示工具。
 * 所有页面内浮层都挂载在独立 Shadow Root 里，页面样式无法串入，退出后零残留。
 */
import { t } from '../lib/i18n';
import { CONTENT_CSS } from './styles';

const HOST_ID = 'fullfold-content-root';

export interface ShadowRootHandle {
  host: HTMLDivElement;
  container: HTMLDivElement;
  shadow: ShadowRoot;
}

let cached: ShadowRootHandle | null = null;

export function ensureShadowRoot(): ShadowRootHandle {
  if (cached && cached.host.isConnected) return cached;
  const existing = document.getElementById(HOST_ID) as HTMLDivElement | null;
  if (existing?.shadowRoot) {
    const container = existing.shadowRoot.querySelector<HTMLDivElement>('.ff-fixed-layer');
    if (container) {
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

/** 浮层全部关闭后移除空 Shadow host，页面上不留任何残余节点。 */
export function removeEmptyShadowUi(): void {
  if (!cached) return;
  if (cached.container.childElementCount > 0) return;
  if (activeToast) return;
  if (cached.host.isConnected) cached.host.remove();
  cached = null;
}

/** 用官方 Fullfold 应用图标；不手绘假 SVG 品牌标。 */
export function createBrandIcon(size = 22): HTMLImageElement {
  const img = document.createElement('img');
  img.className = 'ff-brand-icon';
  img.alt = 'Fullfold';
  img.width = size;
  img.height = size;
  img.draggable = false;
  try {
    img.src = chrome.runtime.getURL(`icons/${size <= 16 ? 16 : size <= 32 ? 32 : 48}.png`);
  } catch {
    img.src = 'icons/48.png';
  }
  return img;
}

export interface ToastOptions {
  /** 在鼠标/图片附近浮出；缺省底部居中。 */
  anchor?: { x: number; y: number };
  durationMs?: number;
  error?: boolean;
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
  container.append(el);

  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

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
  if (result.ok && (result.outcome === 'saved' || result.outcome === undefined)) return t('已存入 Fullfold');
  return result.detail || result.message || t('保存失败，请重试');
}
