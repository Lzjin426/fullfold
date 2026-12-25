/**
 * AI 对话图片在浏览器侧的字节解析（登录态 fetch / Blob / Canvas 兜底）。
 *
 * - `data:` 直接透传；
 * - `blob:` 先在页面上下文 fetch，失败再走 Canvas 截图；
 * - `http(s):` 由后台 `enrichPayloadWithImageBytes` 带 Cookie 抓取；这里提供 Canvas 兜底入口。
 */
import type { ChatImageRef } from './extract';

export interface ChatImageFetchDeps {
  /** 抓取图片字节（测试可注入；默认全局 fetch，携带凭据）。 */
  fetchBlob?: (url: string) => Promise<Blob | null>;
  /** Canvas 兜底（测试可注入；默认在页面里找同 URL 的 img 解码绘制）。 */
  canvasDataUrl?: (url: string) => Promise<string | null>;
}

export interface ResolvedChatImage {
  dataUrl: string;
  via: 'inline' | 'fetch' | 'canvas';
}

/** 把 Blob 编成 data URL（不依赖 FileReader，Node/jsdom 亦可测）。 */
export async function blobToDataUrl(blob: Blob): Promise<string> {
  const buffer = await blob.arrayBuffer();
  const bytes = new Uint8Array(buffer);
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  const base64 = typeof btoa === 'function' ? btoa(binary) : Buffer.from(bytes).toString('base64');
  const mime = blob.type || 'image/png';
  return `data:${mime};base64,${base64}`;
}

async function defaultFetchBlob(url: string): Promise<Blob | null> {
  if (typeof fetch !== 'function') return null;
  try {
    const res = await fetch(url, { credentials: 'include' });
    if (!res.ok) return null;
    const blob = await res.blob();
    return blob.size > 0 ? blob : null;
  } catch {
    return null;
  }
}

/** 在页面里按相同 src 找到已渲染的 img 并绘制到 Canvas（处理受保护/短时效 blob 图）。 */
export async function defaultCanvasDataUrl(url: string): Promise<string | null> {
  if (typeof document === 'undefined') return null;
  const img = Array.from(document.images).find((node) => {
    const src = node.currentSrc || node.src || node.getAttribute('data-src') || '';
    return src === url;
  });
  if (!img) return null;
  try {
    if (!img.complete || img.naturalWidth === 0) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 1500);
        const done = (): void => {
          clearTimeout(timer);
          resolve();
        };
        img.addEventListener('load', done, { once: true });
        img.addEventListener('error', done, { once: true });
      });
    }
    if (img.naturalWidth === 0 || img.naturalHeight === 0) return null;
    const canvas = document.createElement('canvas');
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0);
    return canvas.toDataURL('image/png');
  } catch {
    // 跨源受保护图片会污染 canvas；上层保留远程 URL 并由后台降级验证。
    return null;
  }
}

/** 解析单张对话图片为 data URL；失败返回 null（调用方保留远程 URL）。 */
export async function resolveChatImageDataUrl(
  url: string,
  deps: ChatImageFetchDeps = {},
): Promise<ResolvedChatImage | null> {
  const raw = (url ?? '').trim();
  if (!raw) return null;
  if (/^data:image\//i.test(raw)) return { dataUrl: raw, via: 'inline' };
  const doFetch = deps.fetchBlob ?? defaultFetchBlob;
  const doCanvas = deps.canvasDataUrl ?? defaultCanvasDataUrl;
  // Blob 地址只存在于页面上下文，内容脚本直接 fetch 成功即视为最可靠来源。
  if (raw.startsWith('blob:')) {
    const blob = await doFetch(raw);
    if (blob) {
      try {
        return { dataUrl: await blobToDataUrl(blob), via: 'fetch' };
      } catch {
        // 转码失败继续走 Canvas。
      }
    }
  }
  if (/^https?:\/\//i.test(raw)) {
    const blob = await doFetch(raw);
    if (blob) {
      try {
        return { dataUrl: await blobToDataUrl(blob), via: 'fetch' };
      } catch {
        // 转码失败继续走 Canvas。
      }
    }
  }
  const canvas = await doCanvas(raw);
  if (canvas && /^data:image\//i.test(canvas)) return { dataUrl: canvas, via: 'canvas' };
  return null;
}

/** 对话图片清单 → 供保存单个图片到图库时写入备注的 Prompt 文本。 */
export function promptNoteOf(image: ChatImageRef): string | undefined {
  const prompt = image.prompt.trim();
  return prompt ? `Prompt：${prompt}` : undefined;
}
