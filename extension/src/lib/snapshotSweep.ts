/**
 * 保存整页快照前的「静默扫页」。
 *
 * 背景：很多页面只在视口接近时才渲染图片 / 背景图 / 懒加载块；直接调用
 * `buildSnapshotDocument` 会把它们拍成灰框。扫页时先用当前可见画面盖一层
 * 固定遮罩，再按视口步进滚到底触发渲染；结束后无论成功失败都撤罩并回到
 * 用户原来的滚动位置。遮罩带专属标记，快照生成时会主动剔除，绝不入档。
 */

export const SWEEP_OVERLAY_ATTR = 'data-fullfold-snapshot-overlay';
export const SWEEP_OVERLAY_MESSAGE = 'fullfold:capture-visible-frame';

export interface SnapshotSweepOptions {
  /** 最多滚动步数，防无限下拉。 */
  maxSteps?: number;
  /** 最长扫页时间，防页面持续增长卡死保存。 */
  maxDurationMs?: number;
  /** 页面总高度上限，超过就刹停。 */
  maxHeightPx?: number;
  /** 每步滚动的视口比例。 */
  stepRatio?: number;
  /** 每步等待渲染的毫秒数。 */
  settleMs?: number;
}

export interface SnapshotSweepDeps {
  /** 截图当前可见画面；返回 null 时降级为 DOM 克隆遮罩。 */
  captureVisible?: () => Promise<string | null>;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
}

export interface SnapshotSweepResult {
  swept: boolean;
  steps: number;
  overlay: boolean;
  captured: boolean;
  stoppedBy: 'short' | 'bottom' | 'steps' | 'duration' | 'height' | 'error';
}

const DEFAULT_OPTIONS: Required<SnapshotSweepOptions> = {
  maxSteps: 40,
  maxDurationMs: 2500,
  maxHeightPx: 60_000,
  stepRatio: 0.85,
  settleMs: 90,
};

const MAX_Z_INDEX = '2147483647';

function viewOf(doc: Document): Window | null {
  return doc.defaultView;
}

function viewportHeight(win: Window): number {
  return Math.max(1, win.innerHeight || 800);
}

/** 只有页面还没到底时才值得扫；短页/已到底保持秒存。 */
export function needsSnapshotSweep(doc: Document, win: Window): boolean {
  const viewport = viewportHeight(win);
  const maxY = Math.max(0, (doc.documentElement?.scrollHeight ?? 0) - viewport);
  return maxY > 2 && (win.scrollY || 0) < maxY - 2;
}

async function requestVisibleFrame(): Promise<string | null> {
  const api = (globalThis as unknown as {
    chrome?: { runtime?: { sendMessage?: (message: unknown) => Promise<unknown> } };
  }).chrome;
  if (!api?.runtime?.sendMessage) return null;
  try {
    const response = (await Promise.race([
      api.runtime.sendMessage({ type: SWEEP_OVERLAY_MESSAGE }),
      new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), 1200)),
    ])) as { ok?: boolean; dataUrl?: string } | undefined;
    return response?.ok && typeof response.dataUrl === 'string' && response.dataUrl
      ? response.dataUrl
      : null;
  } catch {
    return null;
  }
}

/** 生成固定遮罩。优先用截图；截图不可用时用当前 body 克隆兜底。 */
export function freezeViewport(doc: Document, frameUrl: string | null): HTMLElement | null {
  try {
    const overlay = doc.createElement('div');
    overlay.setAttribute(SWEEP_OVERLAY_ATTR, '1');
    overlay.setAttribute('aria-hidden', 'true');
    overlay.style.cssText = [
      'position:fixed',
      'inset:0',
      'z-index:' + MAX_Z_INDEX,
      'pointer-events:auto','cursor:progress','touch-action:none',
      'overflow:hidden',
      'background:transparent',
    ].join(';');

    if (frameUrl) {
      const image = doc.createElement('img');
      image.src = frameUrl;
      image.alt = '';
      image.style.cssText =
        'position:absolute;inset:0;width:100%;height:100%;object-fit:cover;display:block';
      overlay.appendChild(image);
    } else if (doc.body) {
      const win = viewOf(doc);
      const clone = doc.body.cloneNode(true) as HTMLElement;
      clone.setAttribute('aria-hidden', 'true');
      for (const node of Array.from(clone.querySelectorAll('script,link,iframe,object,embed'))) {
        node.remove();
      }
      clone.style.position = 'absolute';
      clone.style.left = `-${win?.scrollX || 0}px`;
      clone.style.top = `-${win?.scrollY || 0}px`;
      clone.style.width = `${Math.max(1, doc.documentElement?.clientWidth || 800)}px`;
      clone.style.margin = '0';
      clone.style.pointerEvents = 'none';
      overlay.appendChild(clone);
      const background = win ? win.getComputedStyle(doc.body).backgroundColor : '';
      if (background && background !== 'rgba(0, 0, 0, 0)') {
        overlay.style.background = background;
      }
    } else {
      return null;
    }
    (doc.documentElement ?? doc.body)?.appendChild(overlay);
    return overlay;
  } catch {
    return null;
  }
}

function removeOverlay(doc: Document, overlay: HTMLElement | null): void {
  try {
    overlay?.remove();
    for (const node of Array.from(doc.querySelectorAll(`[${SWEEP_OVERLAY_ATTR}]`))) {
      node.remove();
    }
  } catch {
    // 页面中途导航/销毁时清理失败不应阻断保存。
  }
}

/**
 * 扫页并冻结当前画面。`finally` 一定会撤罩并恢复原始滚动位置。
 * 页面不可滚动、已经到底或没有任何可滚区域时直接返回，不截图也不改滚动。
 */
export async function warmPageForSnapshot(
  doc: Document,
  win: Window,
  options: SnapshotSweepOptions = {},
  deps: SnapshotSweepDeps = {},
): Promise<SnapshotSweepResult> {
  const cfg = { ...DEFAULT_OPTIONS, ...options };
  const sleep = deps.sleep ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  const now = deps.now ?? (() => Date.now());
  const base: SnapshotSweepResult = {
    swept: false,
    steps: 0,
    overlay: false,
    captured: false,
    stoppedBy: 'short',
  };
  if (!needsSnapshotSweep(doc, win)) return base;

  const viewport = viewportHeight(win);
  const originalX = win.scrollX || 0;
  const originalY = win.scrollY || 0;
  const started = now();
  let steps = 0;
  let overlay: HTMLElement | null = null;
  let captured = false;
  let stoppedBy: SnapshotSweepResult['stoppedBy'] = 'bottom';

  try {
    let frame: string | null = null;
    try {
      frame = deps.captureVisible ? await deps.captureVisible() : await requestVisibleFrame();
    } catch {
      frame = null;
    }
    captured = Boolean(frame);
    overlay = freezeViewport(doc, frame);

    while (steps < cfg.maxSteps) {
      if (now() - started >= cfg.maxDurationMs) {
        stoppedBy = 'duration';
        break;
      }
      const height = doc.documentElement?.scrollHeight ?? 0;
      if (height > cfg.maxHeightPx) {
        stoppedBy = 'height';
        break;
      }
      const maxY = Math.max(0, height - viewport);
      const current = win.scrollY || 0;
      if (current >= maxY - 2) {
        stoppedBy = 'bottom';
        break;
      }
      const step = Math.max(240, Math.floor(viewport * cfg.stepRatio));
      win.scrollTo({ top: Math.min(maxY, current + step), left: originalX, behavior: 'auto' });
      steps += 1;
      await sleep(cfg.settleMs);
    }
    if (steps >= cfg.maxSteps && stoppedBy === 'bottom') stoppedBy = 'steps';
    await sleep(cfg.settleMs);
  } catch {
    stoppedBy = 'error';
  } finally {
    removeOverlay(doc, overlay);
    try {
      const maxY = Math.max(0, (doc.documentElement?.scrollHeight ?? 0) - viewport);
      win.scrollTo({
        top: Math.min(originalY, maxY),
        left: originalX,
        behavior: 'auto',
      });
    } catch {
      // 恢复失败只影响用户滚动位置，不能把保存也拖失败。
    }
  }

  return {
    swept: true,
    steps,
    overlay: Boolean(overlay),
    captured,
    stoppedBy,
  };
}
