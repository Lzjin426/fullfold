import { t, tf } from './i18n';
import type { CapturePayload, VideoCapturePayload } from './types';
import type { BridgeEdition } from './edition';
import { extensionEdition } from './edition';

/** 旧版统一 token key；老桌面端（无 edition 字段）继续沿用，保持兼容。 */
const TOKEN_KEY = 'Fullfold.bridgeToken';
const RELEASE_TOKEN_KEY = `${TOKEN_KEY}.release`;
const DEV_TOKEN_KEY = `${TOKEN_KEY}.dev`;
const LAST_RESULT_KEY = 'Fullfold.lastResult';
const OFFLINE_QUEUE_KEY = 'Fullfold.offlineQueue';
const OFFLINE_FAILURES_KEY = 'Fullfold.offlineFailures';
const VIDEO_CONSENT_KEY = 'Fullfold.videoCookieConsent';

function scopedKey(base: string, edition?: BridgeEdition): string {
  const resolved = edition ?? extensionEdition();
  return resolved === 'dev' ? `${base}.dev` : resolved === 'release' ? `${base}.release` : base;
}
/** 是否允许把视频站点的登录状态交给本机桌面端（缺省开启）。 */
export const VIDEO_AUTO_SESSION_KEY = 'Fullfold.videoAutoSession';
/** 离线队列最多保留 20 条；超出时最旧的条目移入失败列表，绝不静默丢弃。 */
export const MAX_OFFLINE_ITEMS = 20;
/** 失败列表只存可读摘要（不含正文/图片字节），同样限 20 条。 */
export const MAX_OFFLINE_FAILURES = 20;
/** 队列逼近上限时开始提醒（还剩 2 条余量）。 */
export const OFFLINE_QUEUE_PRESSURE = MAX_OFFLINE_ITEMS - 2;

export type LastResultKind = 'ok' | 'warn' | 'err' | 'info';

export interface LastCaptureResult {
  at: number;
  ok: boolean;
  message: string;
  /** 提示语义；旧数据没有该字段时按 ok 推断 */
  kind?: LastResultKind;
}

export type OfflineRoute = 'capture' | 'video';

export interface OfflineQueueItem {
  id: string;
  at: number;
  label: string;
  /** 视频条目只含元数据（无视频字节）。 */
  payload: CapturePayload | VideoCapturePayload;
  /** 投递路由；旧数据缺省按 'capture' 走 `/v1/capture`。 */
  route?: OfflineRoute;
  /** 视频条目入队时已确认来源页与当前标签同属该平台可信域名；补存才允许凭既有同意转交登录态。 */
  videoSessionAllowed?: boolean;
  /** 补存失败/未确认的连续次数；用于限制自动重试，不丢记录。 */
  retryCount?: number;
  /** 最近一次失败或未确认的真实原因（来自桌面端报告/传输错误）。 */
  lastError?: string;
  /** 达到自动重试上限后仅供手动同步重试，避免自动循环。 */
  manualRetryOnly?: boolean;
  /** HTTP 200 但报告全零/畸形：保留待确认，不当作成功或永久失败。 */
  pendingConfirmation?: boolean;
}

/** 各桌面端版本（正式版 / 开发版 / 老桌面端）在插件存储里的独立 token key。 */
export function tokenKeyFor(edition: BridgeEdition): string {
  if (edition === 'release') return RELEASE_TOKEN_KEY;
  if (edition === 'dev') return DEV_TOKEN_KEY;
  return TOKEN_KEY;
}

function readStoredToken(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null;
}

/**
 * 读取对应版本的连接 token。
 * - 传 edition：只读该版本自己的槽位，正式版与开发版互不覆盖；
 * - 不传：按当前扩展自身的 edition（正式版 / 开发版）读取对应槽位；未识别构建返回 null；
 * - 旧版统一 key 首次被正式版读取时自动迁移到正式版槽位，升级无需重新配对。
 */
export async function loadToken(edition?: BridgeEdition): Promise<string | null> {
  const resolved = edition ?? extensionEdition();
  if (resolved === 'unknown') return readStoredToken((await chrome.storage.local.get(TOKEN_KEY))[TOKEN_KEY]);
  const key = tokenKeyFor(resolved);
  const data = await chrome.storage.local.get(key);
  const current = readStoredToken(data[key]);
  if (current) return current;
  if (resolved === 'release') {
    const legacy = await chrome.storage.local.get(TOKEN_KEY);
    const old = readStoredToken(legacy[TOKEN_KEY]);
    if (old) {
      await chrome.storage.local.set({ [key]: old });
      await chrome.storage.local.remove(TOKEN_KEY);
      return old;
    }
  }
  return null;
}

export async function saveToken(token: string, edition?: BridgeEdition): Promise<void> {
  const resolved = edition ?? extensionEdition();
  await chrome.storage.local.set({ [tokenKeyFor(resolved)]: token });
}

export interface StoredToken {
  token: string;
  edition: BridgeEdition;
}

/**
 * 桌面端不可达时仍要能本地断开：扫描正式版/开发版与旧版统一 key，
 * 找到任意一个本浏览器已保存的 token（不探测桌面端）。
 */
export async function loadAnyToken(): Promise<StoredToken | null> {
  for (const edition of ['release', 'dev'] as const) {
    const token = readStoredToken((await chrome.storage.local.get(tokenKeyFor(edition)))[tokenKeyFor(edition)]);
    if (token) return { token, edition };
  }
  const legacy = readStoredToken((await chrome.storage.local.get(TOKEN_KEY))[TOKEN_KEY]);
  return legacy ? { token: legacy, edition: 'unknown' } : null;
}

export async function clearToken(edition?: BridgeEdition): Promise<void> {
  if (edition === undefined) {
    for (const key of [RELEASE_TOKEN_KEY, DEV_TOKEN_KEY, TOKEN_KEY]) {
      await chrome.storage.local.remove(key);
    }
    return;
  }
  await chrome.storage.local.remove(tokenKeyFor(edition));
  if (edition === 'release') {
    const legacy = await chrome.storage.local.get(TOKEN_KEY);
    if (legacy[TOKEN_KEY] !== undefined) await chrome.storage.local.remove(TOKEN_KEY);
  }
}

export async function saveLastResult(result: LastCaptureResult): Promise<void> {
  const key = scopedKey(LAST_RESULT_KEY);
  await chrome.storage.local.set({ [key]: result });
  if (key !== LAST_RESULT_KEY) await chrome.storage.local.set({ [LAST_RESULT_KEY]: result });
}

export async function loadLastResult(): Promise<LastCaptureResult | null> {
  const key = scopedKey(LAST_RESULT_KEY);
  const data = await chrome.storage.local.get(key);
  const legacy = key === LAST_RESULT_KEY ? undefined : await chrome.storage.local.get(LAST_RESULT_KEY);
  const value: unknown = data[key] ?? legacy?.[LAST_RESULT_KEY];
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
  const key = scopedKey(OFFLINE_QUEUE_KEY);
  const data = await chrome.storage.local.get(key);
  let raw: unknown = data[key];
  if (raw === undefined && extensionEdition() === 'release') {
    const legacy = await chrome.storage.local.get(OFFLINE_QUEUE_KEY);
    raw = legacy[OFFLINE_QUEUE_KEY];
  }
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
  const value = items.slice(-MAX_OFFLINE_ITEMS);
  const key = scopedKey(OFFLINE_QUEUE_KEY);
  await chrome.storage.local.set({ [key]: value });
  // 正式版保留旧键写入，兼容已有正式版安装。开发版永远不读这个键。
  if (key !== OFFLINE_QUEUE_KEY) await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: value });
}

/** 一条无法自动同步的离线记录（只留摘要，供用户回看/手动重存）。 */
export interface OfflineFailure {
  at: number;
  label: string;
  reason: string;
}

export async function loadOfflineFailures(): Promise<OfflineFailure[]> {
  const key = scopedKey(OFFLINE_FAILURES_KEY);
  const data = await chrome.storage.local.get(key).catch(() => ({}));
  const legacy = key === OFFLINE_FAILURES_KEY ? undefined : await chrome.storage.local.get(OFFLINE_FAILURES_KEY).catch(() => ({}));
  const raw = (data as Record<string, unknown>)[key] ?? (legacy as Record<string, unknown> | undefined)?.[OFFLINE_FAILURES_KEY];
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (item): item is OfflineFailure =>
      typeof item === 'object' &&
      item !== null &&
      typeof (item as OfflineFailure).at === 'number' &&
      typeof (item as OfflineFailure).label === 'string' &&
      typeof (item as OfflineFailure).reason === 'string',
  );
}

/** 把无法恢复的条目记入可见失败列表；返回列表总数。 */
export async function recordOfflineFailures(
  entries: Array<{ label: string; reason: string }>,
): Promise<number> {
  if (entries.length === 0) return (await loadOfflineFailures()).length;
  const existing = await loadOfflineFailures();
  const merged = [
    ...existing,
    ...entries.map((entry) => ({ at: Date.now(), label: entry.label, reason: entry.reason })),
  ].slice(-MAX_OFFLINE_FAILURES);
  const key = scopedKey(OFFLINE_FAILURES_KEY);
  await chrome.storage.local.set({ [key]: merged }).catch(() => undefined);
  if (key !== OFFLINE_FAILURES_KEY) await chrome.storage.local.set({ [OFFLINE_FAILURES_KEY]: merged }).catch(() => undefined);
  return merged.length;
}

export async function clearOfflineFailures(): Promise<void> {
  await chrome.storage.local.remove(OFFLINE_FAILURES_KEY).catch(() => undefined);
}

/** 队列压力提示：接近上限时返回一句提醒，未接近时为 null。 */
export function offlineQueuePressure(count: number): string | null {
  if (count < OFFLINE_QUEUE_PRESSURE) return null;
  return tf('离线队列已有 {0}/{1} 条，快满了；请尽快打开桌面端同步，满后最旧的记录会移到失败列表。', count, MAX_OFFLINE_ITEMS);
}

interface OfflineQueueMutationGlobal {
  __fullfoldOfflineQueueTail?: Promise<void>;
}

/**
 * 串行化离线队列的读取-修改-写回，避免补存进度与发送中入队互相覆盖。
 * 补存发送网络请求时不能持锁，只在真正落盘变更时进入临界区。
 */
export function mutateOfflineQueue<T>(
  mutate: (queue: OfflineQueueItem[]) => Promise<T> | T,
): Promise<T> {
  const holder = globalThis as unknown as OfflineQueueMutationGlobal;
  const previous = holder.__fullfoldOfflineQueueTail ?? Promise.resolve();
  const run = previous.then(
    async () => {
      const queue = await loadOfflineQueue();
      return await mutate(queue);
    },
    async () => {
      const queue = await loadOfflineQueue();
      return await mutate(queue);
    },
  );
  holder.__fullfoldOfflineQueueTail = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

/**
 * 桌面端未运行时暂存到本地离线队列。
 * 为避免超出 chrome.storage.local 配额，超大单条会自动剥离过大的 base64 仅保留 URL 兜底。
 * 视频条目（route='video'）只有元数据，不做剥离。
 */
export async function enqueueOffline(
  payload: CapturePayload | VideoCapturePayload,
  label: string,
  route: OfflineRoute = 'capture',
  options: { videoSessionAllowed?: boolean } = {},
): Promise<number> {
  return mutateOfflineQueue(async (queue) => {
    const compact = route === 'video' ? payload : shrinkIfHuge(payload as CapturePayload);
    queue.push({
      id: `q_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`,
      at: Date.now(),
      label,
      payload: compact,
      ...(route === 'video'
        ? { route, ...(options.videoSessionAllowed === true ? { videoSessionAllowed: true } : {}) }
        : {}),
    });
    const overflow = queue.slice(0, Math.max(0, queue.length - MAX_OFFLINE_ITEMS));
    if (overflow.length > 0) {
      // 队列满：最旧的条目移入失败列表并保留标签，用户仍能在失败列表里看到并手动重存。
      await recordOfflineFailures(
        overflow.map((item) => ({
          label: item.label,
          reason: t('离线队列已满（最多 20 条），这条没有自动同步；请打开桌面端后重新保存。'),
        })),
      );
    }
    const trimmed = queue.slice(-MAX_OFFLINE_ITEMS);
    await saveOfflineQueue(trimmed);
    return trimmed.length;
  });
}

/** 是否已同意「一次性转交小红书登录态」；只记布尔值，不存任何 Cookie。 */
export async function loadVideoCookieConsent(): Promise<boolean> {
  const data = await chrome.storage.local.get(VIDEO_CONSENT_KEY).catch(() => ({}));
  return (data as Record<string, unknown>)[VIDEO_CONSENT_KEY] === true;
}

export async function saveVideoCookieConsent(): Promise<void> {
  await chrome.storage.local.set({ [VIDEO_CONSENT_KEY]: true }).catch(() => undefined);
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
