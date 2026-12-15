/**
 * 整页长截图：分段滚动 + 视口捕获 + Canvas 拼接。
 *
 * 关键约束：
 * - 捕获节流与限频重试统一走 `captureVisibleFrame`（captureWithThrottle 保证发起间隔 ≥ 550ms）；
 * - 滚动前临时把 `scroll-behavior` 覆写为 auto，并显式使用 `behavior: 'instant'`；
 * - 滚完读取实际 `window.scrollY` 计算裁切与粘贴坐标，避免 smooth 滚动或夹取造成错位；
 * - 固定/吸顶元素只在首段保留，后续段隐藏防重复；高度与段数上限截断时输出高度与文案同步收敛。
 */
import { t, tf } from '../lib/i18n';
import {
  outputScaleFor,
  placeFullPageSegment,
  planFullPageCapture,
  type SegmentPlacement,
} from '../lib/screenshotGeometry';
import type { ActionResult } from '../lib/contentMessages';
import { showProgress, showToast } from './ui';
import { captureVisibleFrame, loadImage, saveScreenshotCanvas } from './screenshot';

const CAPTURE_FRAME_DELAY_MS = 140;

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function nextFrame(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

interface SavedStyle {
  el: HTMLElement;
  property: string;
  value: string;
  priority: string;
}

function collectFixedElements(): SavedStyle[] {
  const out: SavedStyle[] = [];
  const all = document.querySelectorAll<HTMLElement>('body *');
  const limit = Math.min(all.length, 12000);
  for (let i = 0; i < limit; i += 1) {
    const el = all[i]!;
    if (el.id === 'fullfold-content-root') continue;
    let position = '';
    try {
      position = getComputedStyle(el).position;
    } catch {
      continue;
    }
    if (position !== 'fixed' && position !== 'sticky') continue;
    out.push({
      el,
      property: 'visibility',
      value: el.style.getPropertyValue('visibility'),
      priority: el.style.getPropertyPriority('visibility'),
    });
  }
  return out;
}

function hideElements(elements: SavedStyle[]): void {
  for (const entry of elements) {
    entry.el.style.setProperty('visibility', 'hidden', 'important');
  }
}

function restoreStyleProperty(elements: SavedStyle[]): void {
  for (const entry of elements) {
    if (entry.value) entry.el.style.setProperty(entry.property, entry.value, entry.priority);
    else entry.el.style.removeProperty(entry.property);
  }
}

/** 临时把根节点与 body 的 scroll-behavior 改为 auto，结束后逐项还原。 */
function overrideScrollBehavior(): SavedStyle[] {
  const targets: HTMLElement[] = [];
  if (document.documentElement) targets.push(document.documentElement);
  if (document.body && document.body !== document.documentElement) targets.push(document.body);
  const saved = targets.map((el) => ({
    el,
    property: 'scroll-behavior',
    value: el.style.getPropertyValue('scroll-behavior'),
    priority: el.style.getPropertyPriority('scroll-behavior'),
  }));
  for (const entry of saved) entry.el.style.setProperty('scroll-behavior', 'auto', 'important');
  return saved;
}

async function scrollToInstant(y: number): Promise<number> {
  window.scrollTo({ top: y, left: 0, behavior: 'instant' as ScrollBehavior });
  await nextFrame();
  await nextFrame();
  await sleep(CAPTURE_FRAME_DELAY_MS);
  return Math.max(0, window.scrollY);
}

interface SegmentShot {
  img: HTMLImageElement;
  placement: SegmentPlacement;
  sourceX: number;
  sourceY: number;
  sourceWidth: number;
  sourceHeight: number;
}

export async function captureFullPageScreenshot(): Promise<ActionResult> {
  const originalScrollX = window.scrollX;
  const originalScrollY = window.scrollY;
  const pageHeight = Math.max(document.documentElement.scrollHeight, document.body.scrollHeight);
  const viewportHeight = window.innerHeight;
  const plan = planFullPageCapture(pageHeight, viewportHeight);
  const total = plan.segments.length;
  const progress = showProgress(tf('正在滚动拼接整页长截图… 1 / {0}', total));
  const fixedElements = collectFixedElements();
  const scrollBehaviorBackup = overrideScrollBehavior();
  let hidden = false;
  try {
    const shots: Array<SegmentShot | null> = [];
    let scaleX = 1;
    let scaleY = 1;
    let outputWidth = 0;
    let capturedBottomCss = 0;

    for (const segment of plan.segments) {
      progress.update(tf('正在滚动拼接整页长截图… {0} / {1}', segment.index + 1, total));
      if (segment.index > 0 && !hidden && fixedElements.length > 0) {
        hideElements(fixedElements);
        hidden = true;
      }
      // 显式 instant 滚动 + scroll-behavior:auto 覆写；段间捕获间隔由 captureVisibleFrame 节流保证 ≥550ms。
      const actualScrollY = await scrollToInstant(segment.targetScrollY);
      const dataUrl = await captureVisibleFrame();
      const img = await loadImage(dataUrl);
      if (segment.index === 0) {
        scaleX = img.naturalWidth / Math.max(1, window.innerWidth);
        scaleY = img.naturalHeight / Math.max(1, window.innerHeight);
        const clientWidth = document.documentElement.clientWidth || window.innerWidth;
        outputWidth = Math.max(1, Math.min(img.naturalWidth, Math.round(clientWidth * scaleX)));
      }
      // 以实际 scrollY 取交集计算裁切位置与页面粘贴坐标，避免滚动被夹取/动画未完成时错位。
      const placement = placeFullPageSegment(segment, actualScrollY, viewportHeight);
      if (placement.sourceHeightCss <= 0) {
        shots.push(null);
        continue;
      }
      const sourceY = Math.min(
        img.naturalHeight - 1,
        Math.max(0, Math.round(placement.sourceTopCss * scaleY)),
      );
      const sourceHeight = Math.min(
        img.naturalHeight - sourceY,
        Math.max(1, Math.round(placement.sourceHeightCss * scaleY)),
      );
      shots.push({
        img,
        placement,
        sourceX: 0,
        sourceY,
        sourceWidth: Math.min(outputWidth, img.naturalWidth),
        sourceHeight,
      });
      capturedBottomCss = Math.max(
        capturedBottomCss,
        placement.destTopCss + placement.sourceHeightCss,
      );
    }

    // 画布高度跟随计划截断后的总高，同时不超过实际捕获到的页面底部，底部绝不留空块。
    const finalHeightCss = Math.min(
      plan.totalHeightCss,
      capturedBottomCss > 0 ? capturedBottomCss : plan.totalHeightCss,
    );
    const rawWidth = Math.max(1, outputWidth);
    const rawHeight = Math.max(1, Math.round(finalHeightCss * scaleY));
    const outputScale = outputScaleFor(rawWidth, rawHeight);
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(rawWidth * outputScale));
    canvas.height = Math.max(1, Math.round(rawHeight * outputScale));
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error(t('截图编码失败，请重试。'));
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';

    plan.segments.forEach((_segment, index) => {
      const shot = shots[index];
      if (!shot) return;
      const destY = Math.round(shot.placement.destTopCss * scaleY * outputScale);
      const destH = Math.max(1, Math.round(shot.placement.sourceHeightCss * scaleY * outputScale));
      const remaining = canvas.height - destY;
      if (remaining <= 0) return;
      ctx.drawImage(
        shot.img,
        shot.sourceX,
        shot.sourceY,
        shot.sourceWidth,
        shot.sourceHeight,
        0,
        destY,
        canvas.width,
        Math.min(destH, remaining),
      );
    });

    const altTitle = document.title || location.hostname;
    const result = await saveScreenshotCanvas(
      canvas,
      plan.truncated
        ? tf('{0} · 整页长截图（前 {1}px）', altTitle, plan.totalHeightCss)
        : tf('{0} · 整页长截图', altTitle),
    );
    progress.close();
    if (result.ok) {
      showToast(result.outcome === 'queued' ? t('已暂存，打开 Fullfold 后自动存入') : t('整页长截图已存入 Fullfold'));
    } else {
      showToast(result.detail || result.message || t('保存失败，请重试'), { error: true, durationMs: 3200 });
    }
    return result;
  } catch (error) {
    progress.close();
    const message = error instanceof Error ? error.message : t('保存失败，请重试');
    showToast(message, { error: true, durationMs: 3200 });
    return { ok: false, message };
  } finally {
    if (hidden) restoreStyleProperty(fixedElements);
    restoreStyleProperty(scrollBehaviorBackup);
    window.scrollTo({
      top: originalScrollY,
      left: originalScrollX,
      behavior: 'instant' as ScrollBehavior,
    });
  }
}
