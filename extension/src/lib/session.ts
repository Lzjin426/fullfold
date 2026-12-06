import type { CapturePayload } from './types';

const TOKEN_KEY = 'Fullfold.bridgeToken';
const LAST_RESULT_KEY = 'Fullfold.lastResult';
const OFFLINE_QUEUE_KEY = 'Fullfold.offlineQueue';
const MAX_OFFLINE_ITEMS = 20;

export type LastResultKind = 'ok' | 'warn' | 'err' | 'info';

export interface LastCaptureResult {
  at: number;
  ok: boolean;
  message: string;
  /** 提示语义；旧数据没有该字段时按 ok 推断 */
  kind?: LastResultKind;
}

export interface OfflineQueueItem {
  id: string;
  at: number;
  label: string;
  payload: CapturePayload;
}

export async function loadToken(): Promise<string | null> {
  const data = await chrome.storage.local.get(TOKEN_KEY);
  const value: unknown = data[TOKEN_KEY];
  return typeof value === 'string' && value.length > 0 ? value : null;
}

export async function saveToken(token: string): Promise<void> {
  await chrome.storage.local.set({ [TOKEN_KEY]: token });
}

export async function clearToken(): Promise<void> {
  await chrome.storage.local.remove(TOKEN_KEY);
}

export async function saveLastResult(result: LastCaptureResult): Promise<void> {
  await chrome.storage.local.set({ [LAST_RESULT_KEY]: result });
}

export async function loadLastResult(): Promise<LastCaptureResult | null> {
  const data = await chrome.storage.local.get(LAST_RESULT_KEY);
  const value: unknown = data[LAST_RESULT_KEY];
  if (typeof value !== 'object' || value === null) return null;
  const v = value as Record<string, unknown>;
  if (typeof v.at !== 'number' || typeof v.ok !== 'boolean' || typeof v.message !== 'string') {
    return null;
  }
  const kind = v.kind;
  const parsedKind: LastResultKind | undefined =
    kind === 'ok' || kind === 'warn' || kind === 'err' || kind === 'info' ? kind : undefined;
  return { at: v.at, ok: v.ok, message: v.message, kind: parsedKind };
}

export async function loadOfflineQueue(): Promise<OfflineQueueItem[]> {
  const data = await chrome.storage.local.get(OFFLINE_QUEUE_KEY);
  const raw: unknown = data[OFFLINE_QUEUE_KEY];
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (item): item is OfflineQueueItem =>
      typeof item === 'object' &&
      item !== null &&
      typeof (item as OfflineQueueItem).id === 'string' &&
      typeof (item as OfflineQueueItem).payload === 'object',
  );
}

export async function saveOfflineQueue(items: OfflineQueueItem[]): Promise<void> {
  await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: items.slice(-MAX_OFFLINE_ITEMS) });
}

/**
 * 桌面端未运行时暂存到本地离线队列。
 * 为避免超出 chrome.storage.local 配额，超大单条会自动剥离过大的 base64 仅保留 URL 兜底。
 */
export async function enqueueOffline(payload: CapturePayload, label: string): Promise<number> {
  const queue = await loadOfflineQueue();
  const compact = shrinkIfHuge(payload);
  queue.push({
    id: `q_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`,
    at: Date.now(),
    label,
    payload: compact,
  });
  const trimmed = queue.slice(-MAX_OFFLINE_ITEMS);
  await saveOfflineQueue(trimmed);
  return trimmed.length;
}

function shrinkIfHuge(payload: CapturePayload): CapturePayload {
  const size = new TextEncoder().encode(JSON.stringify(payload)).byteLength;
  if (size <= 4 * 1024 * 1024) return payload;
  if (payload.kind === 'images') {
    return {
      ...payload,
      images: payload.images.map(({ data_base64: _omit, ...rest }) => rest),
    };
  }
  return {
    ...payload,
    images: payload.images.map(({ data_base64: _omit, ...rest }) => rest),
  };
}
