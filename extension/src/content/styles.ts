import { DROP_TARGET_HOT_SCALE } from '../lib/dragState';

/** content script 遮罩/浮层样式（全部隔离在 Shadow DOM 内，不污染宿主页面）。 */
export const CONTENT_CSS = `
:host { all: initial; }
* { box-sizing: border-box; }

.ff-fixed-layer {
  position: fixed;
  inset: 0;
  pointer-events: none;
  z-index: 2147483647;
  font: 13px/1.45 -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Microsoft YaHei UI", sans-serif;
  -webkit-font-smoothing: antialiased;
  color: #14161a;
  --ff-bg: #ffffff;
  --ff-group: #f5f6f8;
  --ff-seg: #e9ecf0;
  --ff-seg-active: #ffffff;
  --ff-line: rgba(15, 23, 42, 0.085);
  --ff-line-strong: rgba(15, 23, 42, 0.16);
  --ff-t1: #14161a;
  --ff-t2: #5d6472;
  --ff-t3: #8c93a0;
  --ff-hover: rgba(15, 23, 42, 0.048);
  --ff-ink: #18181b;
  --ff-ink-fg: #ffffff;
  --ff-ok: #16a34a;
  --ff-danger: #dc2626;
  --ff-shadow: 0 14px 36px rgba(15, 23, 42, 0.18), 0 2px 6px rgba(15, 23, 42, 0.08), 0 0 0 0.5px rgba(15, 23, 42, 0.10);
}
@media (prefers-color-scheme: dark) {
  .ff-fixed-layer {
    color: #e2e5ec;
    --ff-bg: #1c1d21;
    --ff-group: #23252b;
    --ff-seg: #16171b;
    --ff-seg-active: #2e3139;
    --ff-line: rgba(255, 255, 255, 0.10);
    --ff-line-strong: rgba(255, 255, 255, 0.18);
    --ff-t1: #f2f4f8;
    --ff-t2: #9ba2b0;
    --ff-t3: #6c7380;
    --ff-hover: rgba(255, 255, 255, 0.06);
    --ff-ink: #eef0f4;
    --ff-ink-fg: #141518;
    --ff-ok: #4ade80;
    --ff-danger: #f87171;
    --ff-shadow: 0 18px 42px rgba(0, 0, 0, 0.62), 0 0 0 0.5px rgba(255, 255, 255, 0.12);
  }
}

/* ---------------- 拖拽存原图：第 3 版定点接收区 + 45px 缩略图 ---------------- */
.ff-dock {
  position: fixed;
  left: 0;
  top: 0;
  width: 152px;
  max-width: calc(100vw - 28px);
  height: 54px;
  padding: 0 13px 0 12px;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  gap: 10px;
  isolation: isolate;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Microsoft YaHei UI", sans-serif;
  font-weight: 550;
  font-size: 14px;
  line-height: 1;
  white-space: nowrap;
  color: #181c24;
  letter-spacing: -0.2px;
  border-radius: 15px;
  background: #fffffff5;
  -webkit-backdrop-filter: blur(15px);
  backdrop-filter: blur(15px);
  box-shadow: 0 6px 26px rgba(12, 23, 37, 0.165), 0 1px 5px rgba(0, 0, 0, 0.067),
    inset 0 0 0 1px rgba(255, 255, 255, 0.855), 0 0 0 0.5px rgba(16, 24, 39, 0.11);
  pointer-events: none;
  user-select: none;
  opacity: 0;
  transform: scale(0.91);
  transition: opacity 0.12s ease, transform 0.16s cubic-bezier(0.18, 0.87, 0.38, 1.24),
    background-color 0.13s ease, color 0.13s ease;
}
.ff-dock.on { opacity: 1; transform: scale(1); }
/* 方案 B：起拖浅蓝描边（内描边 1.5px 蓝、外沿 1px 半透明白 + 柔和蓝灰阴影）；
   保存中/已存/排队/失败仍保持原白底状态卡片。 */
.ff-dock:not(.hot):not(.saving):not(.done):not(.queued):not(.error) {
  color: #084cbf;
  background: #edf5ff;
  box-shadow: 0 6px 24px rgba(54, 84, 128, 0.18), 0 1px 4px rgba(24, 41, 68, 0.08),
    inset 0 0 0 1.5px #4086ff, 0 0 0 1px rgba(255, 255, 255, 0.8);
}
.ff-dock.hot {
  background: #105eff;
  color: #ffffff;
  box-shadow: 0 6px 26px rgba(5, 50, 124, 0.22), inset 0 0 0 1px rgba(255, 255, 255, 0.27),
    0 0 0 3px rgba(255, 255, 255, 0.72);
  transform: scale(${DROP_TARGET_HOT_SCALE});
}
.ff-dock img {
  width: 28px;
  height: 28px;
  object-fit: cover;
  border-radius: 8px;
  flex: 0 0 auto;
  display: block;
  background: #ffffff;
}
.ff-dock.hot img { outline: 1.5px solid #ffffff; transform: rotate(-5deg); }
.ff-dock-title {
  flex: 1;
  min-width: 0;
  text-align: center;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.ff-dock-close {
  display: none;
  flex: 0 0 auto;
  width: 22px;
  height: 22px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--ff-t3);
  font-size: 15px;
  font-weight: 500;
  line-height: 1;
  cursor: pointer;
  align-items: center;
  justify-content: center;
}
.ff-dock.saving .ff-dock-close,
.ff-dock.done .ff-dock-close,
.ff-dock.queued .ff-dock-close,
.ff-dock.error .ff-dock-close {
  display: inline-flex;
}
.ff-dock-close:hover {
  background: var(--ff-hover);
  color: var(--ff-t1);
}
.ff-dock-close:focus-visible {
  outline: 2px solid var(--ff-ink);
  outline-offset: 1px;
}
.ff-dock.saving,
.ff-dock.done,
.ff-dock.queued,
.ff-dock.error {
  width: auto;
  min-width: 152px;
  padding: 0 14px;
  pointer-events: auto;
}
.ff-dock.saving .ff-dock-title { color: #5d6472; font-weight: 500; }
.ff-dock.done { box-shadow: 0 6px 26px rgba(12, 23, 37, 0.165), 0 1px 5px rgba(0, 0, 0, 0.067), inset 0 0 0 1px rgba(255, 255, 255, 0.855), 0 0 0 0.5px rgba(22, 163, 74, 0.35); }
.ff-dock.done .ff-dock-title { color: #15803d; }
.ff-dock.done.long {
  width: 152px;
  max-width: calc(100vw - 28px);
  height: auto;
  min-height: 54px;
  padding-top: 8px;
  padding-bottom: 8px;
}
.ff-dock.done.long .ff-dock-title {
  white-space: normal;
  line-height: 1.35;
  font-size: 12.5px;
  font-weight: 500;
  text-align: left;
  overflow-wrap: anywhere;
}
.ff-dock.queued {
  max-width: min(340px, calc(100vw - 28px));
  height: auto;
  min-height: 54px;
  padding-top: 8px;
  padding-bottom: 8px;
  box-shadow: 0 6px 26px rgba(12, 23, 37, 0.165), 0 1px 5px rgba(0, 0, 0, 0.067), inset 0 0 0 1px rgba(255, 255, 255, 0.855), 0 0 0 1px rgba(180, 83, 9, 0.3);
}
.ff-dock.queued .ff-dock-title {
  color: #b45309;
  font-weight: 500;
  font-size: 12.5px;
  line-height: 1.35;
  white-space: normal;
  text-align: left;
}
.ff-dock.error {
  max-width: min(340px, calc(100vw - 28px));
  height: auto;
  min-height: 54px;
  padding-top: 8px;
  padding-bottom: 8px;
  box-shadow: 0 6px 26px rgba(12, 23, 37, 0.165), 0 1px 5px rgba(0, 0, 0, 0.067), inset 0 0 0 1px rgba(255, 255, 255, 0.855), 0 0 0 1px rgba(220, 38, 38, 0.35);
}
.ff-dock.error .ff-dock-title {
  color: #dc2626;
  font-weight: 500;
  font-size: 12.5px;
  line-height: 1.35;
  white-space: normal;
  text-align: left;
}
.ff-brand-icon-missing {
  background: #e5e7eb !important;
  opacity: 0.6;
}
.ff-drag-ghost {
  position: fixed;
  left: -260px;
  top: -260px;
  width: 45px;
  height: 45px;
  box-sizing: border-box;
  border-radius: 10px;
  overflow: hidden;
  border: 2px solid #ffffff;
  background: #ffffff;
  box-shadow: 0 2px 5px rgba(0, 0, 0, 0.13), 0 7px 20px rgba(24, 32, 42, 0.2);
  pointer-events: none;
}
.ff-drag-ghost img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

/* ---------------- 轻提示 ---------------- */
.ff-toast {
  position: fixed;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  max-width: 320px;
  padding: 8px 12px 8px 9px;
  border-radius: 11px;
  border: 1px solid var(--ff-line);
  background: color-mix(in srgb, var(--ff-bg) 90%, transparent);
  -webkit-backdrop-filter: blur(18px) saturate(1.3);
  backdrop-filter: blur(18px) saturate(1.3);
  box-shadow: var(--ff-shadow);
  color: var(--ff-t1);
  font-size: 12.5px;
  font-weight: 500;
  pointer-events: none;
  opacity: 0;
  transition: opacity 0.18s ease;
}
.ff-toast.shown { opacity: 1; }
.ff-toast.closable { pointer-events: auto; }
.ff-toast .ff-brand-icon { width: 18px; height: 18px; border-radius: 5px; }
.ff-toast.error { color: var(--ff-danger); }
.ff-toast-close {
  flex: 0 0 auto;
  width: 20px;
  height: 20px;
  margin-left: 2px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--ff-t2);
  font: 500 15px/1 -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}
.ff-toast-close:hover { background: var(--ff-hover); color: var(--ff-t1); }
.ff-toast-close:focus-visible { outline: 2px solid var(--ff-ink); outline-offset: 1px; }
.ff-toast-progress {
  position: fixed;
  left: 50%;
  bottom: 24px;
  transform: translateX(-50%);
  display: inline-flex;
  align-items: center;
  gap: 9px;
  padding: 9px 14px 9px 10px;
  border-radius: 999px;
  border: 1px solid var(--ff-line);
  background: color-mix(in srgb, var(--ff-bg) 88%, transparent);
  -webkit-backdrop-filter: blur(20px) saturate(1.3);
  backdrop-filter: blur(20px) saturate(1.3);
  box-shadow: var(--ff-shadow);
  color: var(--ff-t1);
  font-size: 12.5px;
  font-weight: 500;
  pointer-events: none;
}
.ff-toast-progress .ff-brand-icon { width: 18px; height: 18px; border-radius: 5px; }

/* ---------------- 通用按钮 ---------------- */
.ff-btn-ink {
  height: 30px;
  padding: 0 12px;
  border: 0;
  border-radius: 8px;
  background: var(--ff-ink);
  color: var(--ff-ink-fg);
  font: 500 12px/1 inherit;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  white-space: nowrap;
}
.ff-btn-ink:hover:not(:disabled) { opacity: 0.9; }
.ff-btn-ink:disabled { opacity: 0.42; cursor: default; }
.ff-btn-sec {
  height: 30px;
  padding: 0 11px;
  border: 1px solid var(--ff-line);
  border-radius: 8px;
  background: var(--ff-bg);
  color: var(--ff-t1);
  font: 500 12px/1 inherit;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  white-space: nowrap;
}
.ff-btn-sec:hover:not(:disabled) { background: var(--ff-hover); }
.ff-btn-sec:disabled { opacity: 0.45; cursor: default; }
.ff-btn-sec.active { background: var(--ff-ink); border-color: var(--ff-ink); color: var(--ff-ink-fg); }

/* ---------------- 挑图画廊 ---------------- */
.ff-gallery-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(15, 23, 42, 0.42);
  -webkit-backdrop-filter: blur(3px);
  backdrop-filter: blur(3px);
  pointer-events: auto;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 22px;
}
.ff-gallery {
  width: min(820px, 100%);
  max-height: min(640px, 100%);
  display: flex;
  flex-direction: column;
  background: var(--ff-bg);
  border: 1px solid var(--ff-line);
  border-radius: 16px;
  box-shadow: 0 26px 70px rgba(15, 23, 42, 0.32), 0 4px 14px rgba(15, 23, 42, 0.10);
  overflow: hidden;
  color: var(--ff-t1);
}
.ff-gallery-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 16px 12px;
  border-bottom: 1px solid var(--ff-line);
  flex-wrap: wrap;
}
.ff-gallery-title-wrap { display: flex; align-items: center; gap: 10px; min-width: 0; }
.ff-gallery-title-wrap .ff-brand-icon { width: 26px; height: 26px; border-radius: 7px; }
.ff-gallery-title { font-size: 14px; font-weight: 600; color: var(--ff-t1); }
.ff-gallery-sub { font-size: 11.5px; color: var(--ff-t3); margin-top: 1px; }
.ff-gallery-filters { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.ff-seg {
  display: inline-flex;
  background: var(--ff-seg);
  padding: 2px;
  border-radius: 8px;
  gap: 2px;
}
.ff-seg button {
  border: 0;
  background: transparent;
  color: var(--ff-t2);
  font: 500 11.5px/1 inherit;
  padding: 5px 9px;
  border-radius: 6px;
  cursor: pointer;
}
.ff-seg button.active {
  background: var(--ff-seg-active);
  color: var(--ff-t1);
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.10);
}
.ff-gallery-body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 16px;
}
.ff-gallery-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}
@media (max-width: 640px) { .ff-gallery-grid { grid-template-columns: repeat(3, minmax(0, 1fr)); } }
.ff-pk-item {
  position: relative;
  display: block;
  width: 100%;
  aspect-ratio: 4 / 3;
  padding: 0;
  border: 2px solid transparent;
  border-radius: 10px;
  overflow: hidden;
  background: var(--ff-group);
  cursor: pointer;
  text-align: left;
}
.ff-pk-item.selected { border-color: var(--ff-ink); }
.ff-pk-item img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
  background: var(--ff-group);
}
.ff-pk-item.failed img { visibility: hidden; }
.ff-pk-item.failed::before {
  content: attr(data-empty-label);
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  color: var(--ff-t3);
}
.ff-pk-check {
  position: absolute;
  top: 7px;
  left: 7px;
  width: 20px;
  height: 20px;
  border-radius: 99px;
  background: rgba(255, 255, 255, 0.88);
  border: 1px solid rgba(0, 0, 0, 0.18);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  font-weight: 700;
  color: transparent;
}
.ff-pk-item.selected .ff-pk-check {
  background: var(--ff-ink);
  border-color: var(--ff-ink);
  color: var(--ff-ink-fg);
}
.ff-pk-res {
  position: absolute;
  bottom: 6px;
  right: 6px;
  font-size: 10px;
  font-weight: 500;
  background: rgba(20, 22, 26, 0.72);
  color: #fff;
  padding: 2px 6px;
  border-radius: 5px;
  font-variant-numeric: tabular-nums;
}
.ff-gallery-empty {
  padding: 46px 12px;
  text-align: center;
  color: var(--ff-t3);
  font-size: 12.5px;
}
.ff-gallery-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 12px 16px;
  border-top: 1px solid var(--ff-line);
  flex-wrap: wrap;
}
.ff-gallery-count { font-size: 12px; color: var(--ff-t2); }
.ff-gallery-actions { display: flex; align-items: center; gap: 8px; }
.ff-gallery-status { font-size: 11.5px; color: var(--ff-t2); }
.ff-gallery-result {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 11px 16px 12px;
  border-top: 1px solid var(--ff-line);
  background: var(--ff-group);
}
.ff-gallery-result[hidden] { display: none; }
.ff-gallery-result-title { font-size: 12.5px; font-weight: 600; color: var(--ff-t1); }
.ff-gallery-result-desc { font-size: 11.5px; line-height: 1.5; color: var(--ff-t2); }

/* ---------------- 区域截图 ---------------- */
.ff-shot-overlay {
  position: fixed;
  inset: 0;
  pointer-events: auto;
  cursor: crosshair;
  z-index: 2147483646;
}
.ff-shot-selection {
  position: fixed;
  border-radius: 4px;
  pointer-events: auto;
  border: 2px solid #ffffff;
  box-shadow: 0 0 0 9999px rgba(15, 23, 42, 0.42), 0 10px 34px rgba(0, 0, 0, 0.28);
  background: transparent;
  pointer-events: auto;
  cursor: move;
}
.ff-handle {
  position: absolute;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: #ffffff;
  border: 1.5px solid #18181b;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.35);
  pointer-events: auto;
}
.ff-handle.nw { left: -6px; top: -6px; cursor: nwse-resize; }
.ff-handle.ne { right: -6px; top: -6px; cursor: nesw-resize; }
.ff-handle.sw { left: -6px; bottom: -6px; cursor: nesw-resize; }
.ff-handle.se { right: -6px; bottom: -6px; cursor: nwse-resize; }
.ff-size-label {
  position: fixed;
  background: var(--ff-ink);
  color: var(--ff-ink-fg);
  font-size: 11px;
  font-weight: 500;
  padding: 3px 8px;
  border-radius: 6px;
  white-space: nowrap;
  pointer-events: none;
  font-variant-numeric: tabular-nums;
}
.ff-crop-bar {
  position: fixed;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 4px 5px 4px 6px;
  border-radius: 12px;
  border: 1px solid rgba(255, 255, 255, 0.62);
  background: color-mix(in srgb, var(--ff-bg) 82%, transparent);
  -webkit-backdrop-filter: blur(20px) saturate(1.35);
  backdrop-filter: blur(20px) saturate(1.35);
  box-shadow: 0 14px 34px rgba(15, 23, 42, 0.22), 0 2px 8px rgba(15, 23, 42, 0.10),
    inset 0 0 0 0.5px rgba(15, 23, 42, 0.06);
  pointer-events: auto;
  cursor: default;
}
.ff-crop-bar .ff-btn-ghost {
  height: 30px;
  padding: 0 11px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--ff-t1);
  font-family: inherit;
  font-size: 12px;
  font-weight: 500;
  line-height: 1;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  white-space: nowrap;
}
.ff-crop-bar .ff-btn-ghost:hover:not(:disabled) { background: var(--ff-hover); }
.ff-crop-bar .ff-btn-ghost:disabled { opacity: 0.45; cursor: default; }
.ff-crop-bar .ff-btn-sec {
  height: 30px;
  padding: 0 11px;
  border-color: transparent;
  border-radius: 8px;
  background: transparent;
  color: var(--ff-t1);
  font-family: inherit;
  font-size: 12px;
  font-weight: 500;
  line-height: 1;
}
.ff-crop-bar .ff-btn-sec:hover:not(:disabled) { background: var(--ff-hover); }
.ff-crop-bar .ff-btn-ink {
  height: 30px;
  padding: 0 13px;
  border-radius: 9px;
  font-family: inherit;
  font-size: 12px;
  font-weight: 550;
  line-height: 1;
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.16);
}
@media (prefers-color-scheme: dark) {
  .ff-crop-bar {
    border-color: rgba(255, 255, 255, 0.12);
    background: color-mix(in srgb, var(--ff-bg) 84%, transparent);
    box-shadow: 0 16px 38px rgba(0, 0, 0, 0.55), 0 2px 8px rgba(0, 0, 0, 0.3),
      inset 0 0 0 0.5px rgba(255, 255, 255, 0.06);
  }
}
.ff-shot-hint {
  position: fixed;
  left: 50%;
  top: 18px;
  transform: translateX(-50%);
  padding: 6px 12px 6px 9px;
  border-radius: 999px;
  border: 1px solid rgba(255, 255, 255, 0.10);
  background: rgba(38, 38, 43, 0.94);
  color: #ffffff;
  box-shadow: 0 10px 26px rgba(15, 23, 42, 0.22), 0 1px 3px rgba(15, 23, 42, 0.16);
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.25;
  white-space: nowrap;
  pointer-events: none;
}
@media (prefers-color-scheme: dark) {
  .ff-shot-hint {
    background: rgba(58, 59, 66, 0.96);
    border-color: rgba(255, 255, 255, 0.14);
    box-shadow: 0 10px 26px rgba(0, 0, 0, 0.45), inset 0 0 0 0.5px rgba(255, 255, 255, 0.06);
  }
}
.ff-shot-hint .ff-brand-icon { width: 17px; height: 17px; border-radius: 5px; }
.ff-kbd {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 18px;
  padding: 0 5px;
  border-radius: 5px;
  background: var(--ff-group);
  border: 1px solid var(--ff-line);
  font-size: 10.5px;
  color: var(--ff-t3);
}
`;
