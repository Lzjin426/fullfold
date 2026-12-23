// Blobs DO：无 R2 绑定时按 512 KiB 分片把对象存进 SQLite，规避单行大小限制。
// 每个对象按 account 对应的 DO 实例隔离，键为 `<kind>/<sha256>`；内部 hub 仅由 Worker/DO 调用。
import { isSha256Hex, isValidObjectKind } from "./objects.js";
import { asUint8Array } from "./auth.js";
import { MAX_OBJECT_BYTES, STORAGE_SPEC } from "./constants.js";
import { execSql, internalJson, queryRows, withTransaction } from "./do_helpers.js";

const SEGMENT_BYTES = STORAGE_SPEC.do_segment_bytes;

export class BlobsDO {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.storage = state.storage;
    this.sql = state.storage.sql;
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS blob_objects (object_key TEXT PRIMARY KEY, size_bytes INTEGER NOT NULL, part_count INTEGER NOT NULL)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS blob_parts (object_key TEXT NOT NULL, part_index INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (object_key, part_index))",
    );
  }

  async fetch(request) {
    const url = new URL(request.url);
    const parts = url.pathname.split("/").filter(Boolean);
    if (parts.length !== 2) return internalJson({ ok: false, reason: "not_found" }, 404);
    const [kind, sha] = parts;
    if (!isValidObjectKind(kind) || !isSha256Hex(sha)) {
      return internalJson({ ok: false, reason: "invalid_object_key" }, 400);
    }
    const key = `${kind}/${sha}`;
    if (request.method === "HEAD") return this.handleHead(key, sha);
    if (request.method === "GET") return this.handleGet(key, sha);
    if (request.method === "PUT") return this.handlePut(request, key);
    if (request.method === "DELETE") return this.handleDelete(key);
    return internalJson({ ok: false, reason: "method_not_allowed" }, 405);
  }

  meta(key) {
    return queryRows(
      this.sql,
      "SELECT size_bytes, part_count FROM blob_objects WHERE object_key = ?",
      key,
    )[0] ?? null;
  }

  handleHead(key, sha) {
    const meta = this.meta(key);
    if (!meta) return new Response(null, { status: 404 });
    return new Response(null, {
      status: 200,
      headers: {
        "content-length": String(Number(meta.size_bytes)),
        "x-object-size": String(Number(meta.size_bytes)),
        etag: `"${sha}"`,
        "cache-control": "no-store",
      },
    });
  }

  handleGet(key, sha) {
    const meta = this.meta(key);
    if (!meta) return new Response(null, { status: 404 });
    const size = Number(meta.size_bytes);
    const out = new Uint8Array(size);
    if (size > 0) {
      const parts = queryRows(
        this.sql,
        "SELECT part_index, data FROM blob_parts WHERE object_key = ? ORDER BY part_index ASC",
        key,
      );
      let offset = 0;
      for (const part of parts) {
        const bytes = asUint8Array(part.data);
        out.set(bytes, offset);
        offset += bytes.length;
      }
      if (offset !== size) return new Response(null, { status: 500 });
    }
    return new Response(out, {
      status: 200,
      headers: {
        "content-type": "application/octet-stream",
        "content-length": String(size),
        "x-object-size": String(size),
        etag: `"${sha}"`,
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
      },
    });
  }

  async handlePut(request, key) {
    const bytes = new Uint8Array(await request.arrayBuffer());
    if (bytes.length > MAX_OBJECT_BYTES) return internalJson({ ok: false, reason: "too_large" }, 413);
    const existing = this.meta(key);
    if (existing) return internalJson({ ok: true, existed: true });
    const partCount = Math.ceil(bytes.length / SEGMENT_BYTES);
    withTransaction(this.storage, () => {
      execSql(this.sql, "DELETE FROM blob_parts WHERE object_key = ?", key);
      for (let index = 0; index < partCount; index += 1) {
        const start = index * SEGMENT_BYTES;
        const end = Math.min(start + SEGMENT_BYTES, bytes.length);
        const segment = bytes.slice(start, end);
        execSql(
          this.sql,
          "INSERT INTO blob_parts (object_key, part_index, data) VALUES (?, ?, ?)",
          key,
          index,
          segment,
        );
      }
      execSql(
        this.sql,
        "INSERT INTO blob_objects (object_key, size_bytes, part_count) VALUES (?, ?, ?)",
        key,
        bytes.length,
        partCount,
      );
    });
    return internalJson({ ok: true, existed: false }, 201);
  }

  handleDelete(key) {
    withTransaction(this.storage, () => {
      execSql(this.sql, "DELETE FROM blob_parts WHERE object_key = ?", key);
      execSql(this.sql, "DELETE FROM blob_objects WHERE object_key = ?", key);
    });
    return internalJson({ ok: true });
  }
}
