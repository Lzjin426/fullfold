/**
 * 图片原图/预览降级提示的单一文案入口：拖拽、右键、批量与正文剪藏共用，
 * 确保受限时如实说明降级或格式转换，绝不把缩略图/转码图说成原图。
 */
import { tf } from './i18n';
import type { BridgeHealth, CapturePayload } from './types';
import { isImageSiteSource } from './imageSite';

/** 主原图不可用、改用页面/站点较小可用版本时的提示；未降级返回空串。 */
export function fallbackDegradedNote(count: number): string {
  if (!Number.isFinite(count) || count <= 0) return '';
  return tf('原图不可用，已降级改用较小可用版本 {0} 张', Math.round(count));
}

/** 旧桌面端没有独立预览能力，扩展把现代格式转成 WebP/PNG 保存时的降级提示。 */
export function formatConvertedDegradedNote(count: number, formats = 'WebP/PNG'): string {
  if (!Number.isFinite(count) || count <= 0) return '';
  return tf(
    '格式已转换：当前桌面端无法保留特殊格式原图，已将 {0} 张转为 {1} 保存（降级，原图未保留）',
    Math.round(count),
    formats || 'WebP/PNG',
  );
}

/** 新桥健康响应是否声明可接收「原图 + 独立预览」；旧桌面端缺字段一律按不支持。 */
export function receiverSupportsOriginalPreview(health: BridgeHealth | null | undefined): boolean {
  return health?.capabilities?.original_preview === true;
}

export interface AdaptedPayload<T extends CapturePayload = CapturePayload> {
  payload: T;
  converted: number;
  formats: string;
  notes: string[];
}

/**
 * 按目标桌面端能力适配载荷：旧桌面端不认 `preview_data_base64`，把现代格式图片降级为
 * 转换后的预览字节并明确提示；新桌面端原样发送（原图字节与预览分离落盘）。
 * 不修改入参对象，离线队列中的原始载荷可以安全复用。
 */
export function adaptPayloadForReceiver<T extends CapturePayload>(
  payload: T,
  health: BridgeHealth | null | undefined,
): AdaptedPayload<T> {
  if (receiverSupportsOriginalPreview(health) || (payload.kind === 'images' && isImageSiteSource(payload.source.url))) {
    return { payload, converted: 0, formats: '', notes: [] };
  }
  let converted = 0;
  const formats = new Set<string>();
  const images = payload.images.map((image) => {
    const maybe = image as { preview_data_base64?: unknown };
    const preview =
      typeof maybe.preview_data_base64 === 'string' ? maybe.preview_data_base64.trim() : '';
    if (!preview || !image.data_base64) return image;
    const lower = preview.toLowerCase();
    if (lower.startsWith('data:image/webp')) formats.add('WebP');
    else if (lower.startsWith('data:image/png')) formats.add('PNG');
    else formats.add('WebP/PNG');
    converted += 1;
    const next = { ...image, data_base64: preview } as typeof image;
    delete (next as { preview_data_base64?: unknown }).preview_data_base64;
    return next;
  });
  if (converted === 0) {
    return { payload, converted: 0, formats: '', notes: [] };
  }
  const formatText = Array.from(formats).join('/');
  return {
    payload: { ...payload, images } as T,
    converted,
    formats: formatText,
    notes: [formatConvertedDegradedNote(converted, formatText)],
  };
}
