// Catalog（轻量目录）规范形状与规范 JSON：派生缓存，不是真源。
// manifest 在 Worker 侧由 LibraryDO 持久化并做 CAS；分片是内容寻址 blob `o/<sha256>`，
// 桌面生成、手机读取；Worker 只严格校验 manifest（不解析分片内容）。
import {
  CATALOG_SPEC,
  MANIFEST_FIELDS,
  MANIFEST_SHARD_FIELDS,
  PREVIEW_FIELDS,
  SHARD_FIELDS,
  SHARD_ITEM_FIELDS,
} from "./constants.js";
import { isPlainObject, isSafeInteger, isSha256Hex, utf8Compare } from "./objects.js";
import { sha256Hex } from "./auth.js";

const LIBRARY_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;
const ITEM_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;
const MAX_SHARDS = CATALOG_SPEC.max_shards;
const SHARD_MAX_BYTES = CATALOG_SPEC.shard_max_bytes;
const MAX_ITEMS_PER_SHARD = 10000;

function hasExactKeys(value, keys) {
  if (!isPlainObject(value)) return false;
  const actual = Object.keys(value);
  if (actual.length !== keys.length) return false;
  for (const key of keys) {
    if (!Object.prototype.hasOwnProperty.call(value, key)) return false;
  }
  return true;
}

function isNullableSha256(value) {
  return value === null || isSha256Hex(value);
}

function isStringArray(value, maxItems) {
  if (!Array.isArray(value) || value.length > maxItems) return false;
  for (const entry of value) {
    if (typeof entry !== "string" || entry.length === 0 || entry.length > 128) return false;
  }
  return true;
}

export function validateCatalogManifest(manifest, expectedLibraryId) {
  if (!hasExactKeys(manifest, MANIFEST_FIELDS)) return false;
  if (manifest.v !== CATALOG_SPEC.version) return false;
  if (typeof manifest.library_id !== "string" || !LIBRARY_ID_RE.test(manifest.library_id)) {
    return false;
  }
  if (expectedLibraryId !== undefined && manifest.library_id !== expectedLibraryId) return false;
  if (!isSafeInteger(manifest.item_count) || manifest.item_count < 0) return false;
  if (!isSafeInteger(manifest.generated_at_ms) || manifest.generated_at_ms < 0) return false;
  if (!Array.isArray(manifest.shards) || manifest.shards.length > MAX_SHARDS) return false;
  if (manifest.item_count === 0 && manifest.shards.length !== 0) return false;
  if (manifest.item_count > 0 && manifest.shards.length === 0) return false;
  const seen = new Set();
  for (const shard of manifest.shards) {
    if (!hasExactKeys(shard, MANIFEST_SHARD_FIELDS)) return false;
    if (!isSha256Hex(shard.sha256)) return false;
    if (seen.has(shard.sha256)) return false;
    seen.add(shard.sha256);
    if (!isSafeInteger(shard.bytes) || shard.bytes <= 0 || shard.bytes > SHARD_MAX_BYTES) {
      return false;
    }
  }
  return true;
}

export function canonicalCatalogManifestText(manifest) {
  return JSON.stringify({
    v: manifest.v,
    library_id: manifest.library_id,
    item_count: manifest.item_count,
    generated_at_ms: manifest.generated_at_ms,
    shards: manifest.shards.map((shard) => ({ sha256: shard.sha256, bytes: shard.bytes })),
  });
}

export async function catalogManifestEtag(manifest) {
  return sha256Hex(canonicalCatalogManifestText(manifest));
}

function validatePreview(preview) {
  if (preview === null) return true;
  if (!hasExactKeys(preview, PREVIEW_FIELDS)) return false;
  if (!isSha256Hex(preview.sha256)) return false;
  if (!isSafeInteger(preview.bytes) || preview.bytes <= 0 || preview.bytes > SHARD_MAX_BYTES) {
    return false;
  }
  if (!isSafeInteger(preview.w) || preview.w <= 0 || preview.w > 65535) return false;
  if (!isSafeInteger(preview.h) || preview.h <= 0 || preview.h > 65535) return false;
  return CATALOG_SPEC.preview_formats.includes(preview.format);
}

function validateShardItem(item) {
  if (!hasExactKeys(item, SHARD_ITEM_FIELDS)) return false;
  if (typeof item.id !== "string" || !ITEM_ID_RE.test(item.id)) return false;
  if (!CATALOG_SPEC.item_kinds.includes(item.kind)) return false;
  if (typeof item.title !== "string") return false;
  if (!isStringArray(item.folders, 64)) return false;
  if (!isStringArray(item.tags, 128)) return false;
  if (!CATALOG_SPEC.item_statuses.includes(item.status)) return false;
  if (typeof item.deleted !== "boolean") return false;
  if (!isSafeInteger(item.added_at_ms) || item.added_at_ms < 0) return false;
  if (!isSafeInteger(item.updated_at_ms) || item.updated_at_ms < 0) return false;
  if (!isSafeInteger(item.bytes) || item.bytes < 0) return false;
  if (!isNullableSha256(item.sha256)) return false;
  if (!isNullableSha256(item.content_sha256)) return false;
  return validatePreview(item.preview);
}

// 分片内容校验：桌面写、手机读；Worker 不解析，但契约测试用同一份规则锁死格式。
export function validateCatalogShard(shard, expectedLibraryId) {
  if (!hasExactKeys(shard, SHARD_FIELDS)) return false;
  if (shard.v !== CATALOG_SPEC.shard_version) return false;
  if (typeof shard.library_id !== "string" || !LIBRARY_ID_RE.test(shard.library_id)) return false;
  if (expectedLibraryId !== undefined && shard.library_id !== expectedLibraryId) return false;
  if (!Array.isArray(shard.items) || shard.items.length > MAX_ITEMS_PER_SHARD) return false;
  let previous = null;
  for (const item of shard.items) {
    if (!validateShardItem(item)) return false;
    if (previous !== null && utf8Compare(previous, item.id) >= 0) return false;
    previous = item.id;
  }
  return true;
}

export function canonicalCatalogShardText(shard) {
  return JSON.stringify({
    v: shard.v,
    library_id: shard.library_id,
    items: shard.items.map((item) => ({
      id: item.id,
      kind: item.kind,
      title: item.title,
      folders: item.folders.slice(),
      tags: item.tags.slice(),
      status: item.status,
      deleted: item.deleted,
      added_at_ms: item.added_at_ms,
      updated_at_ms: item.updated_at_ms,
      bytes: item.bytes,
      sha256: item.sha256,
      content_sha256: item.content_sha256,
      preview: item.preview === null
        ? null
        : {
          sha256: item.preview.sha256,
          bytes: item.preview.bytes,
          w: item.preview.w,
          h: item.preview.h,
          format: item.preview.format,
        },
    })),
  });
}
