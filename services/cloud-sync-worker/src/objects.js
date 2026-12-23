// 同步对象键 / 信封校验与存储适配器（R2 优先，未绑定 R2 时回落 Blobs DO）。
// 服务端不理解 Fullfold 业务 scope，只按冻结协议校验字段、排序与哈希，原样保存字节。
import {
  CHUNK_SIZE_BYTES,
  CHUNK_THRESHOLD_BYTES,
  COMMIT_FIELDS,
  COMMIT_FORMAT,
  FILE_INDEX_CHUNK_FIELDS,
  FILE_INDEX_FIELDS,
  HEAD_FIELDS,
  MAX_FILE_BYTES,
  MAX_OBJECT_BYTES,
  OBJECT_PREFIXES,
  OBJECT_VERSION,
  QUOTA_SPEC,
  TREE_ENTRY_FIELDS,
  TREE_FIELDS,
} from "./constants.js";
import { asUint8Array, sha256Hex } from "./auth.js";

const encoder = new TextEncoder();
const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const SHA256_RE = /^[0-9a-f]{64}$/;
export const OBJECT_KINDS = Object.values(OBJECT_PREFIXES);

export function isSha256Hex(value) {
  return typeof value === "string" && SHA256_RE.test(value);
}

export function isValidObjectKind(value) {
  return typeof value === "string" && OBJECT_KINDS.includes(value);
}

export function isPlainObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function isSafeInteger(value) {
  return typeof value === "number" && Number.isSafeInteger(value);
}

function hasExactKeys(value, keys) {
  if (!isPlainObject(value)) return false;
  const actual = Object.keys(value);
  if (actual.length !== keys.length) return false;
  for (const key of keys) {
    if (!Object.prototype.hasOwnProperty.call(value, key)) return false;
  }
  return true;
}

export function isValidRelativePath(path) {
  if (typeof path !== "string" || path.length === 0) return false;
  if (path.startsWith("/") || path.endsWith("/")) return false;
  if (path.includes("\\") || path.includes("\0")) return false;
  const first = path.charCodeAt(0);
  if (
    path.length >= 2
    && path[1] === ":"
    && ((first >= 65 && first <= 90) || (first >= 97 && first <= 122))
  ) {
    return false;
  }
  for (const segment of path.split("/")) {
    if (segment === "" || segment === "." || segment === "..") return false;
  }
  return true;
}

export function utf8Compare(left, right) {
  const a = encoder.encode(left);
  const b = encoder.encode(right);
  const length = Math.min(a.length, b.length);
  for (let i = 0; i < length; i += 1) {
    if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  }
  if (a.length === b.length) return 0;
  return a.length < b.length ? -1 : 1;
}

export function canonicalFileIndexText(index) {
  return JSON.stringify({
    v: index.v,
    kind: index.kind,
    sha256: index.sha256,
    size: index.size,
    chunk_size: index.chunk_size,
    chunks: index.chunks.map((chunk) => ({ sha: chunk.sha, size: chunk.size })),
  });
}

export function canonicalTreeText(tree) {
  const entries = tree.entries
    .slice()
    .sort((left, right) => utf8Compare(left.path, right.path))
    .map((entry) => ({
      path: entry.path,
      sha: entry.sha,
      size: entry.size,
      chunked: entry.chunked,
    }));
  return JSON.stringify({ v: tree.v, entries });
}

export function canonicalCommitText(commit) {
  return JSON.stringify({
    v: commit.v,
    seq: commit.seq,
    tree: commit.tree,
    parents: commit.parents.slice(),
    device: commit.device,
    device_name: commit.device_name,
    time_ms: commit.time_ms,
    message: commit.message,
    enc: commit.enc,
    app: commit.app,
    format: commit.format,
  });
}

export function canonicalHeadText(head) {
  return JSON.stringify({
    v: head.v,
    seq: head.seq,
    commit: head.commit,
    head_id: head.head_id,
    updated_ms: head.updated_ms,
    device: head.device,
  });
}

function validateFileIndexShape(index, keySha) {
  if (!hasExactKeys(index, FILE_INDEX_FIELDS) || !isPlainObject(index)) return false;
  if (index.v !== OBJECT_VERSION || index.kind !== "chunked") return false;
  if (!isSha256Hex(index.sha256) || index.sha256 !== keySha) return false;
  if (!isSafeInteger(index.size)) return false;
  if (index.size <= CHUNK_THRESHOLD_BYTES || index.size > MAX_FILE_BYTES) return false;
  if (index.chunk_size !== CHUNK_SIZE_BYTES) return false;
  if (!Array.isArray(index.chunks) || index.chunks.length === 0) return false;
  let total = 0;
  for (let i = 0; i < index.chunks.length; i += 1) {
    const chunk = index.chunks[i];
    if (!hasExactKeys(chunk, FILE_INDEX_CHUNK_FIELDS) || !isPlainObject(chunk)) return false;
    if (!isSha256Hex(chunk.sha)) return false;
    if (!isSafeInteger(chunk.size) || chunk.size <= 0 || chunk.size > CHUNK_SIZE_BYTES) {
      return false;
    }
    if (i + 1 < index.chunks.length && chunk.size !== CHUNK_SIZE_BYTES) return false;
    total += chunk.size;
    if (!Number.isSafeInteger(total)) return false;
  }
  return total === index.size;
}

function validateTreeShape(tree) {
  if (!hasExactKeys(tree, TREE_FIELDS) || !isPlainObject(tree)) return false;
  if (tree.v !== OBJECT_VERSION || !Array.isArray(tree.entries)) return false;
  let previous = null;
  for (const entry of tree.entries) {
    if (!hasExactKeys(entry, TREE_ENTRY_FIELDS) || !isPlainObject(entry)) return false;
    if (!isValidRelativePath(entry.path)) return false;
    if (!isSha256Hex(entry.sha)) return false;
    if (!isSafeInteger(entry.size) || entry.size < 0 || entry.size > MAX_FILE_BYTES) {
      return false;
    }
    if (typeof entry.chunked !== "boolean") return false;
    if (entry.chunked !== (entry.size > CHUNK_THRESHOLD_BYTES)) return false;
    if (previous !== null && utf8Compare(previous, entry.path) >= 0) return false;
    previous = entry.path;
  }
  return true;
}

function validateCommitShape(commit) {
  if (!hasExactKeys(commit, COMMIT_FIELDS) || !isPlainObject(commit)) return false;
  if (commit.v !== OBJECT_VERSION || commit.format !== COMMIT_FORMAT) return false;
  if (commit.enc !== "none") return false;
  if (!isSafeInteger(commit.seq) || commit.seq < 1) return false;
  if (!isSha256Hex(commit.tree)) return false;
  if (!Array.isArray(commit.parents)) return false;
  for (const parent of commit.parents) {
    if (!isSha256Hex(parent)) return false;
  }
  if (typeof commit.device !== "string" || commit.device.trim() === "") return false;
  if (typeof commit.device_name !== "string") return false;
  if (!isSafeInteger(commit.time_ms)) return false;
  if (typeof commit.message !== "string") return false;
  if (typeof commit.app !== "string" || commit.app.trim() === "") return false;
  return true;
}

export function validateHeadObject(head) {
  if (!hasExactKeys(head, HEAD_FIELDS) || !isPlainObject(head)) return false;
  if (head.v !== OBJECT_VERSION) return false;
  if (!isSafeInteger(head.seq) || head.seq < 1) return false;
  if (!isSha256Hex(head.commit)) return false;
  if (typeof head.head_id !== "string" || head.head_id.trim() === "") return false;
  if (!isSafeInteger(head.updated_ms)) return false;
  if (typeof head.device !== "string" || head.device.trim() === "") return false;
  return true;
}

function decodeCanonicalJson(bytes, canonicalText) {
  let text;
  try {
    text = UTF8_DECODER.decode(bytes);
  } catch {
    return null;
  }
  if (text !== canonicalText) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

// 返回 { ok: true, kind, value? } 或 { ok: false }；不使用任何业务 scope 字段。
export async function validateObjectEnvelope(kind, sha, bytes) {
  const data = asUint8Array(bytes);
  if (!isValidObjectKind(kind) || !isSha256Hex(sha)) return { ok: false };
  if (data.length > MAX_OBJECT_BYTES) return { ok: false };

  if (kind === "o" || kind === "c") {
    if (kind === "c" && (data.length === 0 || data.length > CHUNK_SIZE_BYTES)) {
      return { ok: false };
    }
    if ((await sha256Hex(data)) !== sha) return { ok: false };
    return { ok: true, kind };
  }

  let text;
  try {
    text = UTF8_DECODER.decode(data);
  } catch {
    return { ok: false };
  }
  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { ok: false };
  }

  if (kind === "i") {
    if (!validateFileIndexShape(parsed, sha)) return { ok: false };
    const canonical = canonicalFileIndexText(parsed);
    if (decodeCanonicalJson(data, canonical) === null) return { ok: false };
    return { ok: true, kind, value: parsed };
  }
  if (kind === "t") {
    if (!validateTreeShape(parsed)) return { ok: false };
    const canonical = canonicalTreeText(parsed);
    if (decodeCanonicalJson(data, canonical) === null) return { ok: false };
    if ((await sha256Hex(data)) !== sha) return { ok: false };
    return { ok: true, kind, value: parsed };
  }
  if (kind === "m") {
    if (!validateCommitShape(parsed)) return { ok: false };
    const canonical = canonicalCommitText(parsed);
    if (decodeCanonicalJson(data, canonical) === null) return { ok: false };
    if ((await sha256Hex(data)) !== sha) return { ok: false };
    return { ok: true, kind, value: parsed };
  }
  return { ok: false };
}

// ---------------------------------------------------------------- 存储适配器

export function storageMode(env) {
  return env && env.R2_BUCKET ? "r2" : "do";
}

function parseQuota(value, fallback) {
  if (value === undefined || value === null || value === "") return fallback;
  const number = typeof value === "number" ? value : Number(value);
  return Number.isSafeInteger(number) && number >= 0 ? number : fallback;
}

export function quotaLimitBytes(env) {
  const r2 = storageMode(env) === "r2";
  return parseQuota(
    r2 ? env?.QUOTA_R2_BYTES : env?.QUOTA_DO_BYTES,
    r2 ? QUOTA_SPEC.default_r2_bytes : QUOTA_SPEC.default_do_bytes,
  );
}

function validateAccountId(accountId) {
  if (typeof accountId !== "string" || !/^[A-Za-z0-9_-]{1,128}$/.test(accountId)) {
    throw new Error("invalid account id");
  }
  return accountId;
}

class R2ObjectStore {
  constructor(bucket, accountId) {
    this.bucket = bucket;
    this.accountId = validateAccountId(accountId);
  }

  key(kind, sha) {
    return `accounts/${this.accountId}/objects/${kind}/${sha}`;
  }

  async head(kind, sha) {
    const object = await this.bucket.head(this.key(kind, sha));
    if (!object) return { exists: false, size: 0 };
    return { exists: true, size: Number(object.size ?? 0) };
  }

  async get(kind, sha) {
    const object = await this.bucket.get(this.key(kind, sha));
    if (!object) return null;
    if (typeof object.arrayBuffer === "function") {
      return new Uint8Array(await object.arrayBuffer());
    }
    if (object.body) {
      return new Uint8Array(await new Response(object.body).arrayBuffer());
    }
    return null;
  }

  async put(kind, sha, bytes) {
    await this.bucket.put(this.key(kind, sha), bytes);
  }

  async delete(kind, sha) {
    await this.bucket.delete(this.key(kind, sha));
  }
}

class BlobsObjectStore {
  constructor(namespace, accountId) {
    this.namespace = namespace;
    this.accountId = validateAccountId(accountId);
  }

  url(kind, sha) {
    return `https://blobs.internal/${kind}/${sha}`;
  }

  async stub() {
    const id = this.namespace.idFromName(this.accountId);
    return this.namespace.get(id);
  }

  async head(kind, sha) {
    const stub = await this.stub();
    const response = await stub.fetch(new Request(this.url(kind, sha), { method: "HEAD" }));
    if (response.status === 404) return { exists: false, size: 0 };
    if (response.status === 200) {
      const size = response.headers.get("x-object-size") ?? response.headers.get("content-length") ?? "0";
      return { exists: true, size: Number(size) };
    }
    throw new Error("blobs head failed");
  }

  async get(kind, sha) {
    const stub = await this.stub();
    const response = await stub.fetch(new Request(this.url(kind, sha), { method: "GET" }));
    if (response.status === 404) return null;
    if (response.status === 200) return new Uint8Array(await response.arrayBuffer());
    throw new Error("blobs get failed");
  }

  async put(kind, sha, bytes) {
    const stub = await this.stub();
    const response = await stub.fetch(new Request(this.url(kind, sha), {
      method: "PUT",
      body: bytes,
    }));
    if (response.status !== 200 && response.status !== 201) {
      throw new Error("blobs put failed");
    }
  }

  async delete(kind, sha) {
    const stub = await this.stub();
    const response = await stub.fetch(new Request(this.url(kind, sha), { method: "DELETE" }));
    if (response.status !== 200) throw new Error("blobs delete failed");
  }
}

export function createObjectStore(env, accountId) {
  if (env && env.R2_BUCKET) {
    return new R2ObjectStore(env.R2_BUCKET, accountId);
  }
  if (env && env.BLOBS && typeof env.BLOBS.idFromName === "function") {
    return new BlobsObjectStore(env.BLOBS, accountId);
  }
  throw new Error("no object storage binding");
}
