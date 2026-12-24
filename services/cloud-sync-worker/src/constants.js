// 协议常量唯一来源：直接加载 ../shared/protocol.json，避免服务端与契约漂移。
import protocol from "../shared/protocol.json" with { type: "json" };

export const PROTOCOL_SPEC = protocol;
export const PROTOCOL_ID = protocol.protocol;
export const SERVICE_NAME = protocol.service;
export const PROTOCOL_VERSION = protocol.protocol_version;
export const OBJECT_VERSION = protocol.object_version;
export const COMMIT_FORMAT = protocol.commit_format;
export const COMMIT_APP = protocol.commit_app;
export const LIMITS = protocol.limits;
export const OBJECT_PREFIXES = protocol.object_keys.prefixes;
export const ERROR_SPEC = protocol.errors;
export const PAIRING_SPEC = protocol.pairing;
export const MOBILE_SPEC = protocol.mobile;
export const CATALOG_SPEC = protocol.catalog;
export const QUOTA_SPEC = protocol.quota;
export const STORAGE_SPEC = protocol.storage;
export const HEAD_FIELDS = protocol.head.fields;
export const FILE_INDEX_FIELDS = protocol.envelopes.file_index.fields;
export const FILE_INDEX_CHUNK_FIELDS = protocol.envelopes.file_index.chunk_fields;
export const TREE_FIELDS = protocol.envelopes.tree.fields;
export const TREE_ENTRY_FIELDS = protocol.envelopes.tree.entry_fields;
export const COMMIT_FIELDS = protocol.envelopes.commit.fields;
export const MANIFEST_FIELDS = protocol.catalog.manifest_fields;
export const MANIFEST_SHARD_FIELDS = protocol.catalog.shard_entry_fields;
export const SHARD_FIELDS = protocol.catalog.shard_fields;
export const SHARD_ITEM_FIELDS = protocol.catalog.shard_item_fields;
export const PREVIEW_FIELDS = protocol.catalog.preview_fields;

export const MAX_OBJECT_BYTES = LIMITS.max_object_bytes;
export const CHUNK_THRESHOLD_BYTES = LIMITS.chunk_threshold_bytes;
export const CHUNK_SIZE_BYTES = LIMITS.chunk_size_bytes;
export const MAX_FILE_BYTES = LIMITS.max_file_bytes;
export const MAX_JSON_BODY_BYTES = 65536;
export const MAX_PAIR_BODY_BYTES = 4096;
export const MAX_CATALOG_BODY_BYTES = 1048576;
