import { t, tf } from './i18n';
import type { CapturePayload, VideoCapturePayload } from './types';
import type { BridgeEdition } from './edition';
import { extensionEdition } from './edition';
import {
  deleteOfflinePayloads,
  getOfflinePayload,
  listOfflinePayloadKeys,
  offlineIdbAvailable,
  offlinePayloadHash,
  putOfflinePayload,
} from './offlineIdb';

/** 旧版统一 token key；老桌面端（无 edition 字段）继续沿用，保持兼容。 */
const TOKEN_KEY = 'Fullfold.bridgeToken';
const RELEASE_TOKEN_KEY = `${TOKEN_KEY}.release`;
const DEV_TOKEN_KEY = `${TOKEN_KEY}.dev`;
const LAST_RESULT_KEY = 'Fullfold.lastResult';
const OFFLINE_QUEUE_KEY = 'Fullfold.offlineQueue';
const OFFLINE_FAILURES_KEY = 'Fullfold.offlineFailures';
const VIDEO_CONSENT_KEY = 'Fullfold.videoCookieConsent';
/** 超过该字符数的载荷放 IndexedDB，避免 chrome.storage.local 配额与序列化卡顿；原图字节绝不剥离。 */
export const INLINE_OFFLINE_PAYLOAD_LIMIT = 256 * 1024;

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
  /** 稳定请求号：超时重试复用同一编号，供桥识别并返回同一次捕获结果。 */
  requestId?: string;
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
  return mutateTokenStorage(() => loadTokenLocked(edition));
}

async function loadTokenLocked(edition?: BridgeEdition): Promise<string | null> {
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

interface TokenMutationGlobal {
  __fullfoldTokenTail?: Promise<void>;
}

/** 串行化 token 槽位的读取-判断-写入，避免旧请求失效与刚完成的新配对交错。 */
function mutateTokenStorage<T>(task: () => Promise<T>): Promise<T> {
  const holder = globalThis as unknown as TokenMutationGlobal;
  const previous = holder.__fullfoldTokenTail ?? Promise.resolve();
  const run = previous.then(task, task);
  holder.__fullfoldTokenTail = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

export async function saveToken(token: string, edition?: BridgeEdition): Promise<void> {
  const resolved = edition ?? extensionEdition();
  await mutateTokenStorage(async () => {
    await chrome.storage.local.set({ [tokenKeyFor(resolved)]: token });
  });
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

/**
 * 清除连接 token。
 * - `expectedToken` 省略：用户主动断开的无条件清除；
 * - 传入 `expectedToken`：仅当槽位当前仍保存着发出该请求时使用的那枚 token 才清除，
 *   防止旧请求迟到的 401 抹掉后来刚配对成功的新 token。
 */
export async function clearToken(edition?: BridgeEdition, expectedToken?: string): Promise<void> {
  await mutateTokenStorage(async () => {
    const removeKey = async (key: string): Promise<void> => {
      if (expectedToken === undefined) {
        await chrome.storage.local.remove(key);
        return;
      }
      const data = await chrome.storage.local.get(key);
      if (readStoredToken((data as Record<string, unknown>)[key]) === expectedToken) {
        await chrome.storage.local.remove(key);
      }
    };
    if (edition === undefined) {
      for (const key of [RELEASE_TOKEN_KEY, DEV_TOKEN_KEY, TOKEN_KEY]) {
        await removeKey(key);
      }
      return;
    }
    await removeKey(tokenKeyFor(edition));
    if (edition === 'release') {
      await removeKey(TOKEN_KEY);
    }
  });
}

/** 生成一次捕获的稳定请求号：同一任务重试（含离线补存）复用同一编号。 */
export function createCaptureRequestId(): string {
  return `cap_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 10)}`;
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

interface StoredOfflineQueueItem extends Omit<OfflineQueueItem, 'payload'> {
  payload?: CapturePayload | VideoCapturePayload;
  payloadRef?: 'idb';
  payloadKey?: string;
}

function isOfflinePayloadObject(value: unknown): value is CapturePayload | VideoCapturePayload {
  return typeof value === 'object' && value !== null;
}

async function readRawQueueKey(): Promise<{ key: string; raw: unknown }> {
  const key = scopedKey(OFFLINE_QUEUE_KEY);
  const data = (await chrome.storage.local.get(key)) as Record<string, unknown>;
  let raw = data?.[key];
  if (raw === undefined && extensionEdition() === 'release') {
    const legacy = (await chrome.storage.local.get(OFFLINE_QUEUE_KEY)) as Record<string, unknown>;
    raw = legacy?.[OFFLINE_QUEUE_KEY];
  }
  return { key, raw };
}

/** 离线队列读取结果：显式区分「空队列」与「读取失败」，失败时调用方必须 fail-closed。 */
export type OfflineQueueLoad =
  | { ok: true; items: OfflineQueueItem[] }
  | { ok: false; error: string };

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * 读取完整离线队列。storage 或任一 IndexedDB 载荷读取失败都返回 `ok:false`，
 * 绝不把截断结果当空队列/部分队列交给写回或载荷清理逻辑。
 */
export async function loadOfflineQueueState(): Promise<OfflineQueueLoad> {
  let raw: unknown;
  try {
    ({ raw } = await readRawQueueKey());
  } catch (error) {
    return { ok: false, error: `离线队列读取失败：${errorText(error)}` };
  }
  if (raw === undefined || raw === null) return { ok: true, items: [] };
  if (!Array.isArray(raw)) return { ok: false, error: '离线队列数据格式无效' };
  const out: OfflineQueueItem[] = [];
  for (const entry of raw) {
    if (typeof entry !== 'object' || entry === null) continue;
    const stored = entry as StoredOfflineQueueItem;
    if (typeof stored.id !== 'string') continue;
    if (stored.payloadRef === 'idb') {
      const key = stored.payloadKey ?? queuePayloadKey(extensionEdition(), stored.id);
      try {
        const payload = await getOfflinePayload(key);
        if (!isOfflinePayloadObject(payload)) {
          return { ok: false, error: `离线载荷缺失或损坏：${stored.id}` };
        }
        const { payloadRef: _ref, payloadKey: _key, ...rest } = stored;
        out.push({ ...rest, payload });
      } catch (error) {
        return { ok: false, error: `离线载荷读取失败：${errorText(error)}` };
      }
      continue;
    }
    if (isOfflinePayloadObject(stored.payload)) {
      out.push(stored as OfflineQueueItem);
    }
  }
  return { ok: true, items: out };
}

/** 读取离线队列；读取失败明确抛错，调用方不得把失败当成空队列覆盖原存储。 */
export async function loadOfflineQueue(): Promise<OfflineQueueItem[]> {
  const state = await loadOfflineQueueState();
  if (!state.ok) throw new Error(state.error);
  return state.items;
}

function queuePayloadKey(edition: BridgeEdition | 'unknown', itemId: string): string {
  return `q:${edition}:${itemId}`;
}

function failurePayloadKey(edition: BridgeEdition | 'unknown', itemId: string): string {
  return `f:${edition}:${itemId}`;
}

async function storedQueueItems(items: OfflineQueueItem[]): Promise<{
  stored: StoredOfflineQueueItem[];
  queueKeys: string[];
}> {
  const edition = extensionEdition();
  const stored: StoredOfflineQueueItem[] = [];
  const queueKeys: string[] = [];
  for (const item of items) {
    const serialized = JSON.stringify(item.payload);
    if (serialized.length > INLINE_OFFLINE_PAYLOAD_LIMIT && offlineIdbAvailable()) {
      const payloadKey = `${queuePayloadKey(edition, item.id)}:${offlinePayloadHash(serialized)}`;
      await putOfflinePayload(payloadKey, item.payload);
      queueKeys.push(payloadKey);
      const { payload: _omit, requestId, ...rest } = item;
      stored.push({
        ...rest,
        ...(requestId ? { requestId } : {}),
        payloadRef: 'idb',
        payloadKey,
      });
    } else {
      // 无 IndexedDB 时仍原样内联保存全部字节，绝不剥离截图；写不下由调用方收到明确失败。
      stored.push(item as StoredOfflineQueueItem);
    }
  }
  return { stored, queueKeys };
}

async function writeQueueAndFailures(
  items: OfflineQueueItem[],
  failures: OfflineFailure[] | null,
  options: { archive?: Array<{ item: OfflineQueueItem; failureId: string }> } = {},
): Promise<void> {
  const edition = extensionEdition();
  const { stored, queueKeys } = await storedQueueItems(items);
  const archivedById = new Map<string, { key: string; payload: CapturePayload | VideoCapturePayload; saved: boolean }>();
  for (const entry of options.archive ?? []) {
    const key = failurePayloadKey(edition, entry.failureId);
    let saved = false;
    if (offlineIdbAvailable()) {
      try {
        saved = await putOfflinePayload(key, entry.item.payload);
      } catch {
        saved = false;
      }
    }
    archivedById.set(entry.failureId, { key, payload: entry.item.payload, saved });
  }
  const preparedFailures = failures?.map((failure) => {
    if (!failure.recoverableId) return failure;
    const stored = archivedById.get(failure.recoverableId);
    if (!stored) return failure;
    if (stored.saved) {
      const { payload: _inline, ...rest } = failure;
      return { ...rest, payloadKey: stored.key };
    }
    // IDB 写入失败/不可用时把完整载荷随失败记录一并原子写入，绝不退化成只有摘要。
    const { payloadKey: _key, ...rest } = failure;
    return { ...rest, payload: stored.payload };
  });
  const payload: Record<string, unknown> = {};
  const queueKey = scopedKey(OFFLINE_QUEUE_KEY);
  payload[queueKey] = stored;
  if (queueKey !== OFFLINE_QUEUE_KEY) payload[OFFLINE_QUEUE_KEY] = stored;
  if (preparedFailures) {
    const failKey = scopedKey(OFFLINE_FAILURES_KEY);
    payload[failKey] = preparedFailures;
    if (failKey !== OFFLINE_FAILURES_KEY) payload[OFFLINE_FAILURES_KEY] = preparedFailures;
  }
  await chrome.storage.local.set(payload);
  // 清理不再被队列引用的 IDB 队列载荷；失败载荷（f: 前缀）保留到用户明确清空失败列表。
  try {
    const referenced = new Set(queueKeys.concat((preparedFailures ?? []).flatMap((f) => (f.payloadKey ? [f.payloadKey] : []))));
    const keysInIdb = await listOfflinePayloadKeys();
    const stale = keysInIdb.filter(
      (key) => key.startsWith(`q:${edition}:`) && !referenced.has(key),
    );
    if (stale.length > 0) await deleteOfflinePayloads(stale);
  } catch {
    // 清理失败不影响本次已提交的队列；下一步保存会再次清理。
  }
}

export async function saveOfflineQueue(items: OfflineQueueItem[]): Promise<void> {
  await writeQueueAndFailures(items.slice(-MAX_OFFLINE_ITEMS), null);
}

/** 一条无法自动同步的离线记录；大载荷仍保存在 IDB 中可恢复，直到用户明确清空失败列表。 */
export interface OfflineFailure {
  at: number;
  label: string;
  reason: string;
  /** 可恢复载荷标识（队列项 ID）；载荷保存在 IndexedDB（或无 IDB 时的内联 payload）。 */
  recoverableId?: string;
  /** 失败载荷的 IndexedDB 键（存在时）。 */
  payloadKey?: string;
  /** 无 IndexedDB 时的内联可恢复载荷兜底。 */
  payload?: CapturePayload | VideoCapturePayload;
}

function normalizeFailure(raw: unknown): OfflineFailure | null {
  if (typeof raw !== 'object' || raw === null) return null;
  const item = raw as Record<string, unknown>;
  if (
    typeof item.at !== 'number' ||
    typeof item.label !== 'string' ||
    typeof item.reason !== 'string'
  ) {
    return null;
  }
  return {
    at: item.at,
    label: item.label,
    reason: item.reason,
    ...(typeof item.recoverableId === 'string' ? { recoverableId: item.recoverableId } : {}),
    ...(typeof item.payloadKey === 'string' ? { payloadKey: item.payloadKey } : {}),
    ...(isOfflinePayloadObject(item.payload) ? { payload: item.payload } : {}),
  };
}

async function readStoredFailures(): Promise<OfflineFailure[]> {
  const key = scopedKey(OFFLINE_FAILURES_KEY);
  const data = (await chrome.storage.local.get(key)) as Record<string, unknown>;
  const legacy =
    key === OFFLINE_FAILURES_KEY
      ? undefined
      : ((await chrome.storage.local.get(OFFLINE_FAILURES_KEY)) as Record<string, unknown>);
  const raw = data?.[key] ?? legacy?.[OFFLINE_FAILURES_KEY];
  if (!Array.isArray(raw)) return [];
  return raw.map(normalizeFailure).filter((item): item is OfflineFailure => item !== null);
}

export async function loadOfflineFailures(): Promise<OfflineFailure[]> {
  try {
    return await readStoredFailures();
  } catch {
    return [];
  }
}

/** 把无法恢复的条目记入可见失败列表；返回列表总数。存储写失败会抛出，绝不吞掉后谎报成功。 */
export async function recordOfflineFailures(
  entries: Array<{ label: string; reason: string }>,
): Promise<number> {
  if (entries.length === 0) return (await readStoredFailures()).length;
  const existing = await readStoredFailures();
  const merged = [
    ...existing,
    ...entries.map((entry) => ({ at: Date.now(), label: entry.label, reason: entry.reason })),
  ].slice(-MAX_OFFLINE_FAILURES);
  const key = scopedKey(OFFLINE_FAILURES_KEY);
  const payload: Record<string, unknown> = { [key]: merged };
  if (key !== OFFLINE_FAILURES_KEY) payload[OFFLINE_FAILURES_KEY] = merged;
  await chrome.storage.local.set(payload);
  return merged.length;
}

export async function clearOfflineFailures(): Promise<void> {
  const existing = await readStoredFailures();
  const keys = existing.map((failure) => failure.payloadKey).filter((key): key is string => Boolean(key));
  const data = await chrome.storage.local.get('Fullfold.offlineFailures').catch(() => ({}));
  for (const failure of (data as Record<string, unknown>)['Fullfold.offlineFailures'] as unknown[] ?? []) {
    const parsed = normalizeFailure(failure);
    if (parsed?.payloadKey) keys.push(parsed.payloadKey);
  }
  await chrome.storage.local.remove(OFFLINE_FAILURES_KEY);
  const scoped = scopedKey(OFFLINE_FAILURES_KEY);
  if (scoped !== OFFLINE_FAILURES_KEY) await chrome.storage.local.remove(scoped);
  if (keys.length > 0) {
    try {
      await deleteOfflinePayloads(Array.from(new Set(keys)));
    } catch {
      // 清理失败只留下不可达旧载荷，不影响用户界面；下次可用同前缀清理。
    }
  }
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
  const runTask = async () => {
    const state = await loadOfflineQueueState();
    if (!state.ok) {
      // fail-closed：读取失败绝不拿截断队列回写或清理未引用载荷，原样保留等待恢复重试。
      throw new Error(`离线队列加载失败，已暂停写入以保护未同步内容：${state.error}`);
    }
    return await mutate(state.items);
  };
  const run = previous.then(runTask, runTask);
  holder.__fullfoldOfflineQueueTail = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

/**
 * 桌面端未运行时暂存到本地离线队列。
 * 大截图/原图字节完整保存（IndexedDB 优先，绝不剥离 data_base64）；
 * 本地存储写不下时明确抛错，由调用方提示失败并保留用户手里的截图。
 */
export async function enqueueOffline(
  payload: CapturePayload | VideoCapturePayload,
  label: string,
  route: OfflineRoute = 'capture',
  options: { videoSessionAllowed?: boolean; requestId?: string } = {},
): Promise<number> {
  return mutateOfflineQueue(async (queue) => {
    // 不剥离/不压缩任何大截图字节：支持二进制的 IDB 队列保存原载荷，容量不足时明确抛错。
    const entry: OfflineQueueItem = {
      id: `q_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`,
      at: Date.now(),
      label,
      payload,
      ...(options.requestId ? { requestId: options.requestId } : {}),
      ...(route === 'video'
        ? { route, ...(options.videoSessionAllowed === true ? { videoSessionAllowed: true } : {}) }
        : {}),
    };
    queue.push(entry);
    const overflow = queue.slice(0, Math.max(0, queue.length - MAX_OFFLINE_ITEMS));
    const trimmed = queue.slice(-MAX_OFFLINE_ITEMS);
    const existing = await readStoredFailures();
    const edition = extensionEdition();
    const archived: Array<{ item: OfflineQueueItem; failureId: string }> = [];
    const newFailures: OfflineFailure[] = [];
    for (const item of overflow) {
      const failureId = item.id;
      archived.push({ item, failureId });
      const failure: OfflineFailure = {
        at: Date.now(),
        label: item.label,
        reason: t('离线队列已满（最多 20 条），这条没有自动同步；请打开桌面端后重新保存。'),
        recoverableId: failureId,
      };
      if (offlineIdbAvailable()) {
        failure.payloadKey = failurePayloadKey(edition, failureId);
      } else {
        failure.payload = item.payload;
      }
      newFailures.push(failure);
    }
    let failures = [...existing, ...newFailures].slice(-MAX_OFFLINE_FAILURES);
    // 超出失败列表上限的最旧摘要不再保留：清理其可恢复载荷引用由下次保存清理。
    failures = failures.slice(-MAX_OFFLINE_FAILURES);
    try {
      await writeQueueAndFailures(trimmed, failures, { archive: archived });
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new Error(
        tf('离线暂存失败：本地存储空间不足或不可写（{0}），请稍后重试或先打开桌面端。', detail),
      );
    }
    return trimmed.length;
  });
}

function failureRecordFor(
  item: OfflineQueueItem,
  reason: string,
): OfflineFailure {
  return {
    at: Date.now(),
    label: item.label,
    reason,
    recoverableId: item.id,
    ...(offlineIdbAvailable() ? {} : { payload: item.payload }),
  };
}

/**
 * 在同一个存储事务（单次 chrome.storage.local.set）中移除已完成的队列项并追加失败摘要；
 * 写失败会抛出且不修改原队列与失败列表，绝不出现「队列已删、失败记录没写」。
 */
export async function completeOfflineQueueItem(
  itemId: string,
  extraFailures: Array<{ label: string; reason: string }> = [],
): Promise<number> {
  return mutateOfflineQueue(async (queue) => {
    const remaining = queue.filter((item) => item.id !== itemId);
    const existing = await readStoredFailures();
    const additions: OfflineFailure[] = extraFailures.map((entry) => ({
      at: Date.now(),
      label: entry.label,
      reason: entry.reason,
    }));
    const failures = [...existing, ...additions].slice(-MAX_OFFLINE_FAILURES);
    await writeQueueAndFailures(remaining, failures);
    return failures.length;
  });
}

/**
 * 永久失败：在同一个存储事务中把队列项原子移入失败状态并保留完整可恢复载荷
 * （IDB 优先；无 IDB 时内联在失败记录中），直到用户明确清空失败列表。
 */
export async function failOfflineQueueItem(
  item: OfflineQueueItem,
  reason: string,
  extraFailures: Array<{ label: string; reason: string }> = [],
): Promise<number> {
  return mutateOfflineQueue(async (queue) => {
    const current = queue.find((entry) => entry.id === item.id) ?? item;
    const remaining = queue.filter((entry) => entry.id !== item.id);
    const existing = await readStoredFailures();
    const failure = failureRecordFor(current, reason);
    const additions: OfflineFailure[] = extraFailures.map((entry) => ({
      at: Date.now(),
      label: entry.label,
      reason: entry.reason,
    }));
    const failures = [...existing, failure, ...additions].slice(-MAX_OFFLINE_FAILURES);
    await writeQueueAndFailures(remaining, failures, {
      archive: [{ item: current, failureId: current.id }],
    });
    return failures.length;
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
