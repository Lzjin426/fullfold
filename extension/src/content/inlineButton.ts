/**
 * 共用页内一键按钮底座（X / Unsplash / 小红书）：
 * - 单色线稿 Fullfold 折角标志 SVG，默认单色 / 悬停品牌蓝 + 柔和圆底 / 已保存点亮 / busy 旋转；
 * - 每个按钮独立 Shadow DOM，页面 CSS 无法污染；点击与 Enter/Space 不冒泡穿透原生操作；
 * - 原生 <button type="button"> 保留 Tab 焦点与键盘可达性，不劫持页面键盘导航。
 */
import { DEV_INLINE, HOST_ATTR } from '../lib/inlineHost';
import { t } from '../lib/i18n';
import {
  inlineBrandMarkSvg,
  inlineButtonLabel,
  inlineButtonTextLabel,
  inlineSpinnerSvg,
  inlineVariantShowsLabel,
  type InlineButtonState,
  type InlineButtonVariant,
  type InlineCaptureKind,
  type InlineSite,
  type InlineTheme,
} from '../lib/inlineClip';

export interface InlineButtonOptions {
  site: InlineSite;
  kind: InlineCaptureKind;
  variant: InlineButtonVariant;
  /** 点击后由后台提取的目标节点（X article / Unsplash figure / 小红书笔记或卡片）。 */
  target: Element;
  onClick: (handle: InlineButtonHandle) => void | Promise<void>;
  theme?: InlineTheme;
}

export interface InlineButtonHandle {
  host: HTMLSpanElement;
  button: HTMLButtonElement;
  readonly site: InlineSite;
  readonly kind: InlineCaptureKind;
  readonly variant: InlineButtonVariant;
  readonly target: Element;
  state: () => InlineButtonState;
  setState: (state: InlineButtonState) => void;
  setTheme: (theme: InlineTheme) => void;
  setVisible: (visible: boolean) => void;
  destroy: () => void;
}

const BASE_CSS = `
:host {
  all: initial;
  --ff-fg: #536471;
  --ff-brand: #2f7cf6;
  --ff-hover-bg: rgba(47, 124, 246, 0.12);
  --ff-cut: #ffffff;
  --ff-saved-cut: var(--ff-cut);
  --ff-focus: #1d9bf0;
  --ff-saved-bg: var(--ff-cut);
}
:host([data-fullfold-inline="x"]) {
  --ff-fg: #536471;
  --ff-brand: #2f7cf6;
  --ff-hover-bg: rgba(47, 124, 246, 0.12);
  --ff-cut: #ffffff;
  --ff-focus: #1d9bf0;
}
:host([data-fullfold-inline="x"][data-ff-theme="dim"]) {
  --ff-fg: #99aab8;
  --ff-brand: #409cff;
  --ff-hover-bg: rgba(64, 156, 255, 0.16);
  --ff-cut: #15202b;
  --ff-focus: #409cff;
}
:host([data-fullfold-inline="x"][data-ff-theme="black"]) {
  --ff-fg: #9199a1;
  --ff-brand: #409cff;
  --ff-hover-bg: rgba(64, 156, 255, 0.16);
  --ff-cut: #000000;
  --ff-focus: #409cff;
}
:host([data-fullfold-inline="unsplash"]) {
  --ff-fg: #222222;
  --ff-brand: #126de7;
  --ff-hover-bg: #e5f1ff;
  --ff-cut: #ffffff;
  --ff-focus: #126de7;
}
:host([data-fullfold-inline="unsplash"][data-ff-theme="dark"]) {
  --ff-fg: #f5f5f5;
  --ff-brand: #8ab4ff;
  --ff-hover-bg: #17325c;
  --ff-cut: #191919;
  --ff-focus: #8ab4ff;
}
:host([data-fullfold-inline="xiaohongshu"]) {
  --ff-fg: #5c5c66;
  --ff-brand: #1674ef;
  --ff-hover-bg: rgba(22, 116, 239, 0.12);
  --ff-cut: #ffffff;
  --ff-focus: #1674ef;
}
:host([data-fullfold-inline="xiaohongshu"][data-ff-theme="dark"]) {
  --ff-fg: #aaaab3;
  --ff-brand: #63a8ff;
  --ff-hover-bg: rgba(99, 168, 255, 0.16);
  --ff-cut: #191919;
  --ff-focus: #63a8ff;
}
:host([data-fullfold-inline="github"]) {
  --ff-fg: #57606a;
  --ff-brand: #0969da;
  --ff-hover-bg: rgba(9, 105, 218, 0.1);
  --ff-cut: #ffffff;
  --ff-focus: #0969da;
  --ff-border: #d0d7de;
  --ff-bg: #f6f8fa;
}
:host([data-fullfold-inline="github"][data-ff-theme="dark"]) {
  --ff-fg: #c9d1d9;
  --ff-brand: #58a6ff;
  --ff-hover-bg: rgba(56, 139, 253, 0.18);
  --ff-cut: #0d1117;
  --ff-focus: #58a6ff;
  --ff-border: #30363d;
  --ff-bg: #21262d;
}
:host([data-fullfold-inline="pinterest"]) {
  --ff-fg: #5f5f5f;
  --ff-brand: #e60023;
  --ff-hover-bg: rgba(230, 0, 35, 0.1);
  --ff-cut: #ffffff;
  --ff-focus: #e60023;
}
:host([data-fullfold-inline="pinterest"][data-ff-theme="dark"]) {
  --ff-fg: #e6e6e6;
  --ff-brand: #ff4d6d;
  --ff-hover-bg: rgba(255, 77, 109, 0.16);
  --ff-cut: #191919;
  --ff-focus: #ff4d6d;
}
:host([data-fullfold-inline="bilibili"]) {
  --ff-fg: #61666d;
  --ff-brand: #00aeec;
  --ff-hover-bg: rgba(0, 174, 236, 0.12);
  --ff-cut: #ffffff;
  --ff-focus: #00aeec;
}
:host([data-fullfold-inline="bilibili"][data-ff-theme="dark"]) {
  --ff-fg: #a8adb5;
  --ff-brand: #33c1f0;
  --ff-hover-bg: rgba(51, 193, 240, 0.16);
  --ff-cut: #18191c;
  --ff-focus: #33c1f0;
}
:host([data-fullfold-inline="wechat"]) {
  --ff-fg: #8c8c8c;
  --ff-brand: #07c160;
  --ff-hover-bg: rgba(7, 193, 96, 0.12);
  --ff-cut: #ffffff;
  --ff-focus: #07c160;
}
:host([data-fullfold-inline="wechat"][data-ff-theme="dark"]) {
  --ff-fg: #a0a0a0;
  --ff-brand: #2ad07a;
  --ff-hover-bg: rgba(42, 208, 122, 0.16);
  --ff-cut: #191919;
  --ff-focus: #2ad07a;
}
:host([data-fullfold-inline="zhihu"]) {
  --ff-fg: #8590a6;
  --ff-brand: #056de8;
  --ff-hover-bg: rgba(5, 109, 232, 0.1);
  --ff-cut: #ffffff;
  --ff-focus: #056de8;
}
:host([data-fullfold-inline="zhihu"][data-ff-theme="dark"]) {
  --ff-fg: #9aa4b2;
  --ff-brand: #3c92ff;
  --ff-hover-bg: rgba(60, 146, 255, 0.16);
  --ff-cut: #1a1a1a;
  --ff-focus: #3c92ff;
}
:host([data-fullfold-inline="unsplash"][data-ff-variant="corner"]),
:host([data-fullfold-inline="unsplash"][data-ff-variant="detail"]),
:host([data-fullfold-inline="pinterest"][data-ff-variant="corner"]) {
  --ff-saved-bg: var(--ff-hover-bg);
}
:host([data-ff-visible="false"]) {
  pointer-events: none;
}
.ff-inline-btn {
  appearance: none;
  -webkit-appearance: none;
  border: 0;
  margin: 0;
  padding: 0;
  width: 34px;
  height: 34px;
  min-width: 34px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  border-radius: 50%;
  background: transparent;
  color: var(--ff-fg);
  font: 500 13px/1 -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Microsoft YaHei UI", sans-serif;
  letter-spacing: 0;
  white-space: nowrap;
  cursor: pointer;
  user-select: none;
  -webkit-tap-highlight-color: transparent;
  transition: background-color 0.16s ease, color 0.16s ease, transform 0.16s ease, opacity 0.16s ease;
}
.ff-inline-btn:active:not(:disabled) {
  transform: scale(0.96);
}
.ff-inline-btn:focus-visible {
  outline: 2px solid var(--ff-focus);
  outline-offset: 2px;
}
.ff-inline-btn:hover:not(:disabled),
.ff-inline-btn:focus-visible {
  color: var(--ff-brand);
  background: var(--ff-hover-bg);
}
.ff-inline-btn[data-state="saved"] {
  color: var(--ff-brand);
}
:host([data-ff-variant="corner"]) .ff-inline-btn,
:host([data-ff-variant="detail"]) .ff-inline-btn {
  background: rgba(255, 255, 255, 0.79);
  -webkit-backdrop-filter: blur(16px);
  backdrop-filter: blur(16px);
  box-shadow: 0 1px 5px rgba(0, 0, 0, 0.13);
  color: #222222;
}
:host([data-ff-variant="corner"][data-ff-theme="dark"]) .ff-inline-btn,
:host([data-ff-variant="detail"][data-ff-theme="dark"]) .ff-inline-btn {
  background: rgba(34, 34, 34, 0.78);
  color: #f5f5f5;
}
:host([data-ff-variant="corner"]) .ff-inline-btn:hover:not(:disabled),
:host([data-ff-variant="corner"]) .ff-inline-btn:focus-visible,
:host([data-ff-variant="corner"]) .ff-inline-btn[data-state="saved"],
:host([data-ff-variant="detail"]) .ff-inline-btn:hover:not(:disabled),
:host([data-ff-variant="detail"]) .ff-inline-btn:focus-visible,
:host([data-ff-variant="detail"]) .ff-inline-btn[data-state="saved"] {
  background: var(--ff-hover-bg);
  color: var(--ff-brand);
}
:host([data-ff-variant="corner"]) .ff-inline-btn {
  border-radius: 10px;
}
:host([data-ff-variant="detail"]) .ff-inline-btn {
  width: auto;
  min-width: 34px;
  padding: 0 10px;
  border-radius: 10px;
}
:host([data-ff-variant="corner"][data-ff-visible="false"]) .ff-inline-btn {
  opacity: 0;
  visibility: hidden;
  pointer-events: none;
}
.ff-mark,
.ff-spinner {
  display: block;
  flex: none;
  fill: none;
  stroke: currentColor;
  stroke-linecap: round;
  stroke-linejoin: round;
}
.ff-mark {
  width: 18px;
  height: 18px;
  stroke-width: 29.167;
}
.ff-crease {
  fill: currentColor;
  stroke-width: 24;
}
:host([data-ff-variant="corner"]) .ff-mark,
:host([data-ff-variant="detail"]) .ff-mark {
  width: 21px;
  height: 21px;
}
:host([data-ff-variant="xhs-toolbar"]) .ff-mark {
  width: 24px;
  height: 24px;
}
:host([data-ff-variant="github-action"]) .ff-inline-btn {
  width: 28px;
  height: 28px;
  min-width: 28px;
  border-radius: 6px;
  border: 1px solid var(--ff-border);
  background: var(--ff-bg);
  color: var(--ff-fg);
}
:host([data-ff-variant="github-action"]) .ff-inline-btn:hover:not(:disabled),
:host([data-ff-variant="github-action"]) .ff-inline-btn:focus-visible,
:host([data-ff-variant="github-action"]) .ff-inline-btn[data-state="saved"] {
  color: var(--ff-brand);
  border-color: var(--ff-brand);
  background: var(--ff-hover-bg);
}
:host([data-ff-variant="github-action"]) .ff-mark {
  width: 16px;
  height: 16px;
}
:host([data-ff-variant="bili-action"]) .ff-inline-btn {
  width: auto;
  min-width: 34px;
  height: 32px;
  padding: 0 10px;
  border-radius: 6px;
  gap: 6px;
  font-size: 13px;
}
:host([data-ff-variant="bili-action"]) .ff-mark {
  width: 20px;
  height: 20px;
}
:host([data-ff-variant="wechat-meta"]) .ff-inline-btn {
  width: 26px;
  height: 26px;
  min-width: 26px;
  opacity: 0.72;
}
:host([data-ff-variant="wechat-meta"]) .ff-inline-btn:hover:not(:disabled),
:host([data-ff-variant="wechat-meta"]) .ff-inline-btn:focus-visible,
:host([data-ff-variant="wechat-meta"]) .ff-inline-btn[data-state="saved"] {
  opacity: 1;
}
:host([data-ff-variant="wechat-meta"]) .ff-mark {
  width: 16px;
  height: 16px;
}
:host([data-ff-variant="zhihu-action"]) .ff-inline-btn {
  width: 32px;
  height: 32px;
  min-width: 32px;
}
:host([data-ff-variant="zhihu-action"]) .ff-mark {
  width: 20px;
  height: 20px;
}
.ff-spinner {
  display: none;
  width: 17px;
  height: 17px;
  stroke-width: 1.8;
}
.ff-inline-btn[data-state="busy"] .ff-mark {
  display: none;
}
.ff-inline-btn[data-state="busy"] .ff-spinner {
  display: block;
  animation: ff-spin 0.76s linear infinite;
}
:host([data-ff-article]) .ff-inline-btn[data-state="saved"] .ff-mark {
  display: none;
}
:host([data-ff-article]) .ff-inline-btn[data-state="saved"]::after {
  content: "✓";
  font: bold 20px/1 system-ui;
  color: #00a56a;
}
.ff-inline-btn[data-state="saved"] .ff-sheet {
  fill: currentColor;
}
.ff-inline-btn[data-state="saved"] .ff-crease {
  fill: var(--ff-saved-bg);
  stroke: var(--ff-saved-bg);
  stroke-width: 32;
}
.ff-label {
  display: inline-block;
  line-height: 1;
}
@keyframes ff-spin {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .ff-inline-btn {
    transition: opacity 0.14s ease;
  }
  .ff-inline-btn:active:not(:disabled) {
    transform: none;
  }
  .ff-inline-btn[data-state="busy"] .ff-spinner {
    animation-duration: 1.6s;
  }
}
`;

function hostLayoutCss(variant: InlineButtonVariant): string {
  switch (variant) {
    case 'x-action':
      return (
        'display:flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 34px!important;align-self:center!important;height:20px!important;' +
        'margin:0 1px!important;padding:0!important;border:0!important;background:none!important;' +
        'line-height:1!important;position:static!important;float:none!important;'
      );
    case 'corner':
      return (
        'position:absolute!important;top:10px!important;left:10px!important;z-index:5!important;' +
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'width:34px!important;height:34px!important;margin:0!important;padding:0!important;' +
        'border:0!important;background:none!important;float:none!important;'
      );
    case 'detail':
      return (
        'display:inline-flex!important;align-items:center!important;flex:0 0 auto!important;' +
        'margin:0 4px!important;padding:0!important;border:0!important;background:none!important;' +
        'position:static!important;float:none!important;'
      );
    case 'github-action':
      return (
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 auto!important;margin:0 0 0 4px!important;padding:0!important;border:0!important;' +
        'background:none!important;position:static!important;float:none!important;vertical-align:middle!important;'
      );
    case 'bili-action':
      return (
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 auto!important;margin:0 0 0 8px!important;padding:0!important;border:0!important;' +
        'background:none!important;position:static!important;float:none!important;vertical-align:middle!important;'
      );
    case 'wechat-meta':
      return (
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 auto!important;margin:0 0 0 8px!important;padding:0!important;border:0!important;' +
        'background:none!important;position:static!important;float:none!important;vertical-align:middle!important;'
      );
    case 'zhihu-action':
      return (
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 auto!important;margin:0 4px!important;padding:0!important;border:0!important;' +
        'background:none!important;position:static!important;float:none!important;vertical-align:middle!important;'
      );
    case 'xhs-toolbar':
    default:
      return (
        'display:inline-flex!important;align-items:center!important;justify-content:center!important;' +
        'flex:0 0 auto!important;margin:0 2px!important;padding:0!important;border:0!important;' +
        'background:none!important;position:static!important;float:none!important;'
      );
  }
}

export function createInlineButton(options: InlineButtonOptions): InlineButtonHandle {
  const { site, kind, variant, target, onClick } = options;
  const host = document.createElement('span');
  host.className = 'ff-inline-host';
  host.setAttribute(HOST_ATTR, site);
  host.setAttribute('data-fullfold-inline', site);
  host.setAttribute('data-fullfold-inline-kind', kind);
  host.setAttribute('data-ff-variant', variant);
  host.setAttribute('data-ff-state', 'idle');
  host.setAttribute('data-ff-theme', options.theme ?? 'light');
  host.setAttribute('data-ff-visible', 'true');
  // 宿主可能被页面通用 span 规则污染：内联 all:initial!important 先归零，再锁定布局。
  host.style.cssText = `all:initial!important;${hostLayoutCss(variant)}`;

  if (DEV_INLINE && variant === 'corner') host.style.setProperty('left', '50px', 'important');

  const shadow = host.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = BASE_CSS + (DEV_INLINE ? `
    .ff-inline-btn { position: relative; }
    .ff-inline-btn::after {
      content: 'DEV'; position: absolute; bottom: 0; right: 0;
      font: bold 8px/10px system-ui; padding: 0 2px; border-radius: 3px;
      background: var(--ff-brand); color: white; pointer-events: none;
    }` : '');
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'ff-inline-btn';
  button.dataset.state = 'idle';
  button.innerHTML =
    inlineBrandMarkSvg() +
    inlineSpinnerSvg() +
    (inlineVariantShowsLabel(variant) ? '<span class="ff-label"></span>' : '');
  shadow.append(style, button);

  let currentState: InlineButtonState = 'idle';
  let destroyed = false;

  const sync = (): void => {
    const label = currentState === 'busy' && host.hasAttribute('data-ff-article')
      ? t('正在剪藏全文')
      : inlineButtonLabel(site, kind, currentState);
    host.setAttribute('data-ff-state', currentState);
    button.dataset.state = currentState;
    button.title = DEV_INLINE ? `Fullfold Dev · ${label}` : label;
    button.setAttribute('aria-label', button.title);
    button.setAttribute('aria-busy', currentState === 'busy' ? 'true' : 'false');
    const labelEl = button.querySelector<HTMLSpanElement>('.ff-label');
    if (labelEl) labelEl.textContent = inlineButtonTextLabel(currentState, variant);
  };

  const handleClick = (event: MouseEvent): void => {
    event.preventDefault();
    event.stopPropagation();
    if (currentState === 'busy') return;
    try {
      void Promise.resolve(onClick(handle)).catch(() => undefined);
    } catch {
      // 回调同步抛错不得穿透到页面。
    }
  };
  const stopActivationKey = (event: KeyboardEvent): void => {
    if (event.key === 'Enter' || event.key === ' ') event.stopPropagation();
  };
  const stopHostClick = (event: MouseEvent): void => {
    event.stopPropagation();
  };
  button.addEventListener('click', handleClick);
  button.addEventListener('keydown', stopActivationKey);
  button.addEventListener('keyup', stopActivationKey);
  host.addEventListener('click', stopHostClick);
  sync();

  const handle: InlineButtonHandle = {
    host,
    button,
    site,
    kind,
    variant,
    target,
    state: () => currentState,
    setState(state: InlineButtonState) {
      if (destroyed) return;
      currentState = state;
      sync();
    },
    setTheme(theme: InlineTheme) {
      if (destroyed) return;
      host.setAttribute('data-ff-theme', theme);
    },
    setVisible(visible: boolean) {
      if (destroyed) return;
      host.setAttribute('data-ff-visible', visible ? 'true' : 'false');
      // 宿主 inline 用了 all:initial!important，需同步以 important 放出/拦住命中测试。
      host.style.setProperty('pointer-events', visible ? 'auto' : 'none', 'important');
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      button.removeEventListener('click', handleClick);
      button.removeEventListener('keydown', stopActivationKey);
      button.removeEventListener('keyup', stopActivationKey);
      host.removeEventListener('click', stopHostClick);
      host.remove();
    },
  };
  return handle;
}
