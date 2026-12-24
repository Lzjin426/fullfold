// Library Durable Object：串行 head CAS、提交/树对象存在与信封校验、原子提交日志。
// 对象只读校验与 Worker 共用 objects.js，不解析 Fullfold 业务 scope。
import {
  canonicalHeadText,
  createObjectStore,
  isSafeInteger,
  validateHeadObject,
  validateObjectEnvelope,
} from "./objects.js";
import {
  canonicalCatalogManifestText,
  catalogManifestEtag,
  validateCatalogManifest,
} from "./catalog.js";
import { execSql, internalJson, queryRows, SerialQueue, withTransaction } from "./do_helpers.js";

const ACCOUNT_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;

export class LibraryDO {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.storage = state.storage;
    this.sql = state.storage.sql;
    this.queue = new SerialQueue();
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS head (id INTEGER PRIMARY KEY CHECK (id = 1), head_id TEXT NOT NULL, seq INTEGER NOT NULL, commit_sha TEXT NOT NULL, tree_sha TEXT NOT NULL, head_json TEXT NOT NULL, updated_ms INTEGER NOT NULL, device TEXT NOT NULL)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS commit_log (seq INTEGER PRIMARY KEY, head_id TEXT NOT NULL, commit_sha TEXT NOT NULL, tree_sha TEXT NOT NULL, parents_json TEXT NOT NULL, device TEXT NOT NULL, device_name TEXT NOT NULL, time_ms INTEGER NOT NULL, message TEXT NOT NULL, app TEXT NOT NULL, recorded_at_ms INTEGER NOT NULL)",
    );
    // Catalog 可变清单：派生缓存 + CAS，独立于 head/commit/tree。
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS catalog (id INTEGER PRIMARY KEY CHECK (id = 1), etag TEXT NOT NULL, manifest_json TEXT NOT NULL, updated_ms INTEGER NOT NULL)",
    );
  }

  async fetch(request) {
    const url = new URL(request.url);
    let body = null;
    if (request.method !== "GET") {
      try {
        body = await request.json();
      } catch {
        return internalJson({ ok: false, reason: "invalid_request" });
      }
    }
    return this.queue.run(async () => {
      if (url.pathname === "/head/get") return internalJson(this.getHead());
      if (url.pathname === "/head/put") return internalJson(await this.putHead(body));
      if (url.pathname === "/catalog/get") return internalJson(this.getCatalog());
      if (url.pathname === "/catalog/put") return internalJson(await this.putCatalog(body));
      return internalJson({ ok: false, reason: "not_found" }, 404);
    });
  }

  readHeadRow() {
    return queryRows(
      this.sql,
      "SELECT head_id, seq, commit_sha, tree_sha, head_json, updated_ms, device FROM head WHERE id = 1",
    )[0] ?? null;
  }

  parseHeadRow(row) {
    if (!row) return null;
    return JSON.parse(row.head_json);
  }

  getHead() {
    const row = this.readHeadRow();
    if (!row) return { ok: true, head: null, etag: null };
    return { ok: true, head: this.parseHeadRow(row), etag: row.head_id };
  }

  async putHead(body) {
    if (!body || typeof body !== "object" || Array.isArray(body)) {
      return { ok: false, reason: "invalid_head" };
    }
    if (!validateHeadObject(body.head)) {
      return { ok: false, reason: "invalid_head" };
    }
    const head = body.head;
    const expectedEtag = body.expectedEtag === undefined ? null : body.expectedEtag;
    const hasExpectedEtag = body.hasExpectedEtag === true;
    const currentRow = this.readHeadRow();
    const currentHead = this.parseHeadRow(currentRow);

    // CAS 条件先在 DO 内串行判定；缺少 expected_etag 不算 null。
    if (!currentRow) {
      if (!hasExpectedEtag || expectedEtag !== null || head.seq !== 1) {
        return { ok: false, reason: "conflict", current: null };
      }
    } else if (
      !hasExpectedEtag
      || typeof expectedEtag !== "string"
      || expectedEtag !== currentRow.head_id
      || head.seq !== Number(currentRow.seq) + 1
    ) {
      return { ok: false, reason: "conflict", current: currentHead };
    }

    if (
      typeof body.accountId !== "string"
      || !ACCOUNT_ID_RE.test(body.accountId)
      || !isSafeInteger(body.nowMs)
    ) {
      return { ok: false, reason: "invalid_request" };
    }

    const store = createObjectStore(this.env, body.accountId);
    const commitBytes = await store.get("m", head.commit);
    if (!commitBytes) return { ok: false, reason: "invalid_head" };
    const commitCheck = await validateObjectEnvelope("m", head.commit, commitBytes);
    if (!commitCheck.ok) return { ok: false, reason: "invalid_head" };
    const commit = commitCheck.value;
    if (commit.seq !== head.seq) return { ok: false, reason: "invalid_head" };

    const treeBytes = await store.get("t", commit.tree);
    if (!treeBytes) return { ok: false, reason: "invalid_head" };
    const treeCheck = await validateObjectEnvelope("t", commit.tree, treeBytes);
    if (!treeCheck.ok) return { ok: false, reason: "invalid_head" };

    if (currentRow && !commit.parents.includes(currentRow.commit_sha)) {
      return { ok: false, reason: "invalid_parent" };
    }

    const headJson = canonicalHeadText(head);
    withTransaction(this.storage, () => {
      if (currentRow) {
        execSql(
          this.sql,
          "UPDATE head SET head_id = ?, seq = ?, commit_sha = ?, tree_sha = ?, head_json = ?, updated_ms = ?, device = ? WHERE id = 1",
          head.head_id,
          head.seq,
          head.commit,
          commit.tree,
          headJson,
          head.updated_ms,
          head.device,
        );
      } else {
        execSql(
          this.sql,
          "INSERT INTO head (id, head_id, seq, commit_sha, tree_sha, head_json, updated_ms, device) VALUES (1, ?, ?, ?, ?, ?, ?, ?)",
          head.head_id,
          head.seq,
          head.commit,
          commit.tree,
          headJson,
          head.updated_ms,
          head.device,
        );
      }
      execSql(
        this.sql,
        "INSERT INTO commit_log (seq, head_id, commit_sha, tree_sha, parents_json, device, device_name, time_ms, message, app, recorded_at_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        head.seq,
        head.head_id,
        head.commit,
        commit.tree,
        JSON.stringify(commit.parents),
        commit.device,
        commit.device_name,
        commit.time_ms,
        commit.message,
        commit.app,
        body.nowMs,
      );
    });

    return {
      ok: true,
      etag: head.head_id,
      commit: {
        seq: head.seq,
        commitSha: head.commit,
        treeSha: commit.tree,
        parents: commit.parents,
        device: commit.device,
        timeMs: commit.time_ms,
      },
    };
  }

  getCatalog() {
    const row = queryRows(this.sql, "SELECT etag, manifest_json FROM catalog WHERE id = 1")[0];
    if (!row) return { ok: true, manifest: null, etag: null };
    let manifest;
    try {
      manifest = JSON.parse(row.manifest_json);
    } catch {
      return { ok: false, reason: "storage_error" };
    }
    return { ok: true, manifest, etag: row.etag };
  }

  async putCatalog(body) {
    if (!body || typeof body !== "object" || Array.isArray(body)) {
      return { ok: false, reason: "invalid_catalog" };
    }
    if (
      typeof body.libraryId !== "string"
      || !ACCOUNT_ID_RE.test(body.libraryId)
      || !isSafeInteger(body.nowMs)
    ) {
      return { ok: false, reason: "invalid_request" };
    }
    const manifest = body.manifest;
    if (!validateCatalogManifest(manifest, body.libraryId)) {
      return { ok: false, reason: "invalid_catalog" };
    }
    const canonical = canonicalCatalogManifestText(manifest);
    const etag = await catalogManifestEtag(manifest);
    const expectedEtag = body.expectedEtag === undefined ? null : body.expectedEtag;
    const hasExpectedEtag = body.hasExpectedEtag === true;
    const currentRow = queryRows(this.sql, "SELECT etag, manifest_json FROM catalog WHERE id = 1")[0];

    // CAS 语义与 /v1/head 一致：新建要求 expected_etag=null，更新要求匹配当前 etag。
    if (!currentRow) {
      if (!hasExpectedEtag || expectedEtag !== null) {
        return { ok: false, reason: "conflict", current: null, etag: null };
      }
    } else if (
      !hasExpectedEtag
      || typeof expectedEtag !== "string"
      || expectedEtag !== currentRow.etag
    ) {
      let current = null;
      try {
        current = JSON.parse(currentRow.manifest_json);
      } catch {
        current = null;
      }
      return { ok: false, reason: "conflict", current, etag: currentRow.etag };
    }

    withTransaction(this.storage, () => {
      if (currentRow) {
        execSql(
          this.sql,
          "UPDATE catalog SET etag = ?, manifest_json = ?, updated_ms = ? WHERE id = 1",
          etag,
          canonical,
          body.nowMs,
        );
      } else {
        execSql(
          this.sql,
          "INSERT INTO catalog (id, etag, manifest_json, updated_ms) VALUES (1, ?, ?, ?)",
          etag,
          canonical,
          body.nowMs,
        );
      }
    });
    return { ok: true, etag };
  }
}
