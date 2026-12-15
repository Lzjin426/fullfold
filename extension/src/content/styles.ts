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

/* ---------------- 右上角拖拽接收区（拖拽存原图） ---------------- */
.ff-dock {
  position: fixed;
  top: 12px;
  right: 16px;
  max-width: min(340px, calc(100vw - 32px));
  padding: 9px 14px 9px 10px;
  border-radius: 999px;
  border: 1px solid var(--ff-line);
  background: color-mix(in srgb, var(--ff-bg) 84%, transparent);
  -webkit-backdrop-filter: blur(22px) saturate(1.35);
  backdrop-filter: blur(22px) saturate(1.35);
  box-shadow: var(--ff-shadow);
  pointer-events: auto;
  display: inline-flex;
  align-items: center;
  gap: 9px;
  opacity: 0;
  transform: translateY(-4px);
  transition: opacity 0.16s ease, transform 0.16s ease, border-color 0.14s ease,
    background 0.14s ease, box-shadow 0.14s ease;
  user-select: none;
  cursor: default;
}
.ff-dock.shown { opacity: 1; transform: translateY(0); }
.ff-dock .ff-brand-icon { width: 22px; height: 22px; border-radius: 6px; flex: 0 0 auto; }
.ff-dock-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--ff-t1);
  line-height: 1.35;
  word-break: break-word;
}
.ff-dock-check {
  display: none;
  flex: 0 0 auto;
  width: 16px;
  height: 16px;
  align-items: center;
  justify-content: center;
  color: var(--ff-ok);
}
.ff-dock-check svg { width: 16px; height: 16px; display: block; }
.ff-dock.hot {
  border-color: color-mix(in srgb, var(--ff-ok) 55%, transparent);
  background: color-mix(in srgb, var(--ff-bg) 90%, var(--ff-ok) 10%);
  box-shadow: 0 12px 30px rgba(22, 163, 74, 0.16), 0 2px 6px rgba(15, 23, 42, 0.06),
    0 0 0 1px color-mix(in srgb, var(--ff-ok) 22%, transparent);
}
.ff-dock.saving { cursor: progress; }
.ff-dock.saving .ff-dock-title { color: var(--ff-t2); font-weight: 500; }
.ff-dock.done {
  border-color: color-mix(in srgb, var(--ff-ok) 48%, transparent);
}
.ff-dock.done .ff-dock-check { display: inline-flex; }
.ff-dock.error {
  border-color: color-mix(in srgb, var(--ff-danger) 42%, transparent);
}
.ff-dock.error .ff-dock-title { color: var(--ff-danger); font-weight: 500; }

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
.ff-toast .ff-brand-icon { width: 18px; height: 18px; border-radius: 5px; }
.ff-toast.error { color: var(--ff-danger); }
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
  gap: 5px;
  padding: 5px 6px;
  border-radius: 10px;
  border: 1px solid var(--ff-line);
  background: var(--ff-bg);
  box-shadow: var(--ff-shadow);
  pointer-events: auto;
  cursor: default;
}
.ff-crop-bar .ff-btn-sec, .ff-crop-bar .ff-btn-ink { height: 28px; }
.ff-shot-hint {
  position: fixed;
  left: 50%;
  top: 18px;
  transform: translateX(-50%);
  padding: 8px 14px 8px 10px;
  border-radius: 999px;
  border: 1px solid var(--ff-line);
  background: color-mix(in srgb, var(--ff-bg) 88%, transparent);
  -webkit-backdrop-filter: blur(18px) saturate(1.3);
  backdrop-filter: blur(18px) saturate(1.3);
  box-shadow: var(--ff-shadow);
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--ff-t2);
  pointer-events: none;
}
.ff-shot-hint .ff-brand-icon { width: 18px; height: 18px; border-radius: 5px; }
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
