/**
 * 离线队列大载荷的 IndexedDB 持久层：支持较大字符串/结构化对象，不依赖 chrome.storage.local 配额。
 * 环境没有 IndexedDB（测试或受限运行时）时调用方回退为内联存储；写入失败会明确返回错误。
 */
const DB_NAME = 'fullfold-offline-payloads';
const STORE = 'payloads';

function hasIndexedDb(): boolean {
  return typeof indexedDB !== 'undefined' && indexedDB !== null;
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB_NAME, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(STORE)) db.createObjectStore(STORE);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error('indexeddb_open_failed'));
  });
}

async function withStore<T>(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => IDBRequest<T> | void,
): Promise<T | undefined> {
  if (!hasIndexedDb()) return undefined;
  const db = await openDb();
  try {
    return await new Promise<T | undefined>((resolve, reject) => {
      const tx = db.transaction(STORE, mode);
      let request: IDBRequest<T> | void;
      try {
        request = run(tx.objectStore(STORE));
      } catch (error) {
        reject(error);
        return;
      }
      tx.oncomplete = () => {
        const result = request && 'result' in request ? (request as IDBRequest<T>).result : undefined;
        resolve(result);
      };
      tx.onerror = () => reject(tx.error ?? new Error('indexeddb_tx_failed'));
      tx.onabort = () => reject(tx.error ?? new Error('indexeddb_tx_aborted'));
    });
  } finally {
    db.close();
  }
}

/** 是否具备持久化大载荷的能力。 */
export function offlineIdbAvailable(): boolean {
  return hasIndexedDb();
}

export async function putOfflinePayload(key: string, value: unknown): Promise<boolean> {
  if (!hasIndexedDb()) return false;
  await withStore('readwrite', (store) => {
    store.put(value, key);
  });
  return true;
}

export async function getOfflinePayload<T = unknown>(key: string): Promise<T | undefined> {
  if (!hasIndexedDb()) return undefined;
  const value = await withStore<T>('readonly', (store) => store.get(key) as IDBRequest<T>);
  return value;
}

export async function deleteOfflinePayloads(keys: readonly string[]): Promise<void> {
  if (!hasIndexedDb() || keys.length === 0) return;
  await withStore('readwrite', (store) => {
    for (const key of keys) store.delete(key);
  });
}

export async function listOfflinePayloadKeys(): Promise<string[]> {
  if (!hasIndexedDb()) return [];
  const keys = await withStore<IDBValidKey[]>('readonly', (store) => store.getAllKeys());
  return (keys ?? []).map(String);
}

/** 稳定的 64 位 FNV 哈希（十六进制），用于内容寻址的队列载荷键。 */
export function offlinePayloadHash(text: string): string {
  let hash = 0xcbf29ce484222325n;
  const prime = 0x100000001b3n;
  for (let i = 0; i < text.length; i += 1) {
    hash ^= BigInt(text.charCodeAt(i));
    hash = (hash * prime) & 0xffffffffffffffffn;
  }
  return hash.toString(16).padStart(16, '0');
}
