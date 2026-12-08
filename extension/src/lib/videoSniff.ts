/**
 * 每个标签页最近嗅探到的媒体地址，存 chrome.storage.session（Service Worker 回收后仍在，浏览器重启清空）。
 */
import { addSniffed, applyNavigation, type SniffRecord, type SniffedVideo } from './video';

const KEY_PREFIX = 'Fullfold.sniff.';

function keyFor(tabId: number): string {
  return `${KEY_PREFIX}${tabId}`;
}

function isSniffRecord(value: unknown): value is SniffRecord {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.pageUrl === 'string' && Array.isArray(v.items);
}

export async function loadSniffRecord(tabId: number): Promise<SniffRecord> {
  const key = keyFor(tabId);
  const data = await chrome.storage.session.get(key);
  const raw: unknown = data[key];
  return isSniffRecord(raw) ? raw : { pageUrl: '', items: [] };
}

export async function loadSniffedVideos(tabId: number): Promise<SniffedVideo[]> {
  return (await loadSniffRecord(tabId)).items;
}

/**
 * 串行队列：任务按入队顺序逐个执行，前一个失败不影响后一个；返回值/异常原样交还调用方。
 */
export function createSerialQueue(): <T>(task: () => Promise<T>) => Promise<T> {
  let chain: Promise<unknown> = Promise.resolve();
  return (task) => {
    const next = chain.then(task, task);
    chain = next.catch(() => {});
    return next;
  };
}

/**
 * 写入端（仅 background 使用）：同一上下文内所有读-改-写经 promise 链串行化，
 * 避免并发 webRequest 事件互相覆盖。
 */
export function createSniffWriter() {
  const enqueue = createSerialQueue();

  return {
    /** 返回 true 表示是新地址 */
    record(tabId: number, item: SniffedVideo): Promise<boolean> {
      return enqueue(async () => {
        const current = await loadSniffRecord(tabId);
        const { record, added } = addSniffed(current, item);
        if (added) await chrome.storage.session.set({ [keyFor(tabId)]: record });
        return added;
      });
    },
    navigate(tabId: number, pageUrl: string): Promise<boolean> {
      return enqueue(async () => {
        const current = await loadSniffRecord(tabId);
        const { record, cleared } = applyNavigation(current, pageUrl);
        if (record !== current) await chrome.storage.session.set({ [keyFor(tabId)]: record });
        return cleared;
      });
    },
    clear(tabId: number): Promise<void> {
      return enqueue(() => chrome.storage.session.remove(keyFor(tabId)));
    },
    /** 关闭总开关时清掉本扩展所有嗅探记录；与 record 共用同一条队列，避免清理后又被迟到的写入补回。 */
    clearAll(): Promise<void> {
      return enqueue(async () => {
        const all = await chrome.storage.session.get(null);
        const keys = Object.keys(all).filter((key) => key.startsWith(KEY_PREFIX));
        if (keys.length > 0) await chrome.storage.session.remove(keys);
      });
    },
  };
}
