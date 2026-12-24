// Account Durable Object：唯一账号初始化、一次性配对码原子消费、按对象记账配额与库注册。
// 所有修改在 DO 内串行并在单个 SQLite 事务完成；密钥与配对码均只存 SHA-256 哈希。
import { constantTimeEqual, deriveConnectionKey, sha256Hex } from "./auth.js";
import { isSafeInteger, isSha256Hex } from "./objects.js";
import { MAX_MOBILE_LABEL_LENGTH } from "./mobile.js";
import { execSql, internalJson, queryRows, SerialQueue, withTransaction } from "./do_helpers.js";

const ID_RE = /^[A-Za-z0-9_-]{1,128}$/;
const PAIRING_RETENTION_MS = 24 * 60 * 60 * 1000;
const MOBILE_TOKEN_ID_RE = /^mt_[A-Za-z0-9_-]{22}$/;

function isObjectKey(value) {
  return typeof value === "string" && value.length >= 3 && value.length <= 200;
}

export class AccountDO {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.storage = state.storage;
    this.sql = state.storage.sql;
    this.queue = new SerialQueue();
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS account (id INTEGER PRIMARY KEY CHECK (id = 1), account_id TEXT NOT NULL, library_id TEXT NOT NULL, qk_sha256 TEXT NOT NULL, created_at_ms INTEGER NOT NULL)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS pairing_codes (code_hash TEXT PRIMARY KEY, created_at_ms INTEGER NOT NULL, expires_at_ms INTEGER NOT NULL, used_at_ms INTEGER)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS objects (object_key TEXT PRIMARY KEY, size_bytes INTEGER NOT NULL, stored_at_ms INTEGER NOT NULL)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS libraries (library_id TEXT PRIMARY KEY, account_id TEXT NOT NULL, created_at_ms INTEGER NOT NULL)",
    );
    // 手机只读凭据：只存 SHA-256 哈希与元数据，绝不存 qm_ 明文。
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS mobile_tokens (token_id TEXT PRIMARY KEY, token_sha256 TEXT NOT NULL UNIQUE, account_id TEXT NOT NULL, library_id TEXT NOT NULL, scope TEXT NOT NULL, label TEXT, created_at_ms INTEGER NOT NULL, last_used_at_ms INTEGER, revoked_at_ms INTEGER)",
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
      if (url.pathname === "/authorize") return internalJson(this.authorize(body));
      if (url.pathname === "/setup") return internalJson(this.setup(body));
      if (url.pathname === "/pairing-codes") return internalJson(this.createPairingCode(body));
      if (url.pathname === "/pair") return internalJson(await this.consumePairingCode(body));
      if (url.pathname === "/mobile/pair") return internalJson(this.mobilePair(body));
      if (url.pathname === "/mobile/authorize") return internalJson(this.authorizeMobile(body));
      if (url.pathname === "/mobile/tokens/list") return internalJson(this.listMobileTokens());
      if (url.pathname === "/mobile/tokens/revoke") return internalJson(this.revokeMobileToken(body));
      if (url.pathname === "/objects/reserve") return internalJson(this.reserveObject(body));
      if (url.pathname === "/objects/release") return internalJson(this.releaseObject(body));
      return internalJson({ ok: false, reason: "not_found" }, 404);
    });
  }

  authorize(body) {
    if (!body || !isSha256Hex(body.qkSha256)) return { ok: false };
    const row = queryRows(this.sql, "SELECT account_id, library_id, qk_sha256 FROM account WHERE id = 1")[0];
    if (!row) return { ok: false };
    if (!constantTimeEqual(body.qkSha256, row.qk_sha256)) return { ok: false };
    return { ok: true, accountId: row.account_id, libraryId: row.library_id };
  }

  setup(body) {
    if (
      !body
      || typeof body.accountId !== "string" || !ID_RE.test(body.accountId)
      || typeof body.libraryId !== "string" || !ID_RE.test(body.libraryId)
      || !isSha256Hex(body.qkSha256)
      || !isSafeInteger(body.nowMs)
    ) {
      return { ok: false, reason: "invalid_request" };
    }
    return withTransaction(this.storage, () => {
      const existing = queryRows(this.sql, "SELECT account_id FROM account WHERE id = 1")[0];
      if (existing) return { ok: false, reason: "already_initialized" };
      execSql(
        this.sql,
        "INSERT INTO account (id, account_id, library_id, qk_sha256, created_at_ms) VALUES (1, ?, ?, ?, ?)",
        body.accountId,
        body.libraryId,
        body.qkSha256,
        body.nowMs,
      );
      execSql(
        this.sql,
        "INSERT INTO libraries (library_id, account_id, created_at_ms) VALUES (?, ?, ?)",
        body.libraryId,
        body.accountId,
        body.nowMs,
      );
      return { ok: true };
    });
  }

  createPairingCode(body) {
    if (
      !body
      || !isSha256Hex(body.codeHash)
      || !isSafeInteger(body.nowMs)
      || !isSafeInteger(body.ttlMs) || body.ttlMs <= 0
      || !isSafeInteger(body.maxActive) || body.maxActive < 1
    ) {
      return { ok: false, reason: "invalid_request" };
    }
    const nowMs = body.nowMs;
    const expiresAtMs = nowMs + body.ttlMs;
    if (!Number.isSafeInteger(expiresAtMs)) return { ok: false, reason: "invalid_request" };
    return withTransaction(this.storage, () => {
      execSql(
        this.sql,
        "DELETE FROM pairing_codes WHERE used_at_ms IS NULL AND expires_at_ms <= ?",
        nowMs - PAIRING_RETENTION_MS,
      );
      execSql(
        this.sql,
        "DELETE FROM pairing_codes WHERE used_at_ms IS NOT NULL AND expires_at_ms <= ?",
        nowMs - PAIRING_RETENTION_MS,
      );
      const countRow = queryRows(
        this.sql,
        "SELECT COUNT(*) AS count FROM pairing_codes WHERE used_at_ms IS NULL AND expires_at_ms > ?",
        nowMs,
      )[0];
      if (Number(countRow?.count ?? 0) >= body.maxActive) {
        const nextRow = queryRows(
          this.sql,
          "SELECT MIN(expires_at_ms) AS next FROM pairing_codes WHERE used_at_ms IS NULL AND expires_at_ms > ?",
          nowMs,
        )[0];
        const next = Number(nextRow?.next ?? nowMs + 1);
        return {
          ok: false,
          reason: "too_many_pairing_codes",
          retryAfterMs: Math.max(1, next - nowMs),
        };
      }
      execSql(
        this.sql,
        "INSERT INTO pairing_codes (code_hash, created_at_ms, expires_at_ms, used_at_ms) VALUES (?, ?, ?, NULL)",
        body.codeHash,
        nowMs,
        expiresAtMs,
      );
      return { ok: true, expiresAtMs };
    });
  }

  async consumePairingCode(body) {
    if (!body || !isSha256Hex(body.codeHash) || !isSafeInteger(body.nowMs)) {
      return { ok: false, reason: "pair_invalid" };
    }
    const nowMs = body.nowMs;
    const account = queryRows(
      this.sql,
      "SELECT account_id, qk_sha256 FROM account WHERE id = 1",
    )[0];
    if (!account) return { ok: false, reason: "pair_invalid" };
    const code = queryRows(
      this.sql,
      "SELECT expires_at_ms, used_at_ms FROM pairing_codes WHERE code_hash = ?",
      body.codeHash,
    )[0];
    if (!code) return { ok: false, reason: "pair_invalid" };
    if (code.used_at_ms !== null && code.used_at_ms !== undefined) {
      return { ok: false, reason: "pair_invalid" };
    }
    if (Number(code.expires_at_ms) <= nowMs) return { ok: false, reason: "pair_expired" };

    const token = this.env && this.env.SETUP_TOKEN;
    if (typeof token !== "string" || token.length === 0) {
      return { ok: false, reason: "pair_unavailable" };
    }
    let qk;
    try {
      qk = await deriveConnectionKey(token, account.account_id);
    } catch {
      return { ok: false, reason: "pair_unavailable" };
    }
    const qkHash = await sha256Hex(qk);
    if (!constantTimeEqual(qkHash, account.qk_sha256)) {
      return { ok: false, reason: "pair_unavailable" };
    }
    withTransaction(this.storage, () => {
      execSql(
        this.sql,
        "UPDATE pairing_codes SET used_at_ms = ? WHERE code_hash = ? AND used_at_ms IS NULL",
        nowMs,
        body.codeHash,
      );
    });
    return { ok: true, qk };
  }

  // 消费与桌面共用的一次性配对码，原子签发 qm_ 只读凭据（Worker 只传哈希，DO 不落明文）。
  mobilePair(body) {
    if (
      !body
      || !isSha256Hex(body.codeHash)
      || !isSha256Hex(body.qmSha256)
      || typeof body.tokenId !== "string" || !MOBILE_TOKEN_ID_RE.test(body.tokenId)
      || !isSafeInteger(body.nowMs)
      || !isSafeInteger(body.maxActive) || body.maxActive < 1
    ) {
      return { ok: false, reason: "pair_invalid" };
    }
    let label = null;
    if (body.label !== undefined && body.label !== null) {
      if (typeof body.label !== "string" || body.label.length > MAX_MOBILE_LABEL_LENGTH) {
        return { ok: false, reason: "pair_invalid" };
      }
      label = body.label.length === 0 ? null : body.label;
    }
    const nowMs = body.nowMs;
    return withTransaction(this.storage, () => {
      const account = queryRows(this.sql, "SELECT account_id, library_id FROM account WHERE id = 1")[0];
      if (!account) return { ok: false, reason: "pair_invalid" };
      const code = queryRows(
        this.sql,
        "SELECT expires_at_ms, used_at_ms FROM pairing_codes WHERE code_hash = ?",
        body.codeHash,
      )[0];
      if (!code) return { ok: false, reason: "pair_invalid" };
      if (code.used_at_ms !== null && code.used_at_ms !== undefined) {
        return { ok: false, reason: "pair_used" };
      }
      if (Number(code.expires_at_ms) <= nowMs) return { ok: false, reason: "pair_expired" };
      const countRow = queryRows(
        this.sql,
        "SELECT COUNT(*) AS count FROM mobile_tokens WHERE revoked_at_ms IS NULL",
      )[0];
      if (Number(countRow?.count ?? 0) >= body.maxActive) {
        return { ok: false, reason: "too_many_mobile_tokens" };
      }
      execSql(
        this.sql,
        "UPDATE pairing_codes SET used_at_ms = ? WHERE code_hash = ? AND used_at_ms IS NULL",
        nowMs,
        body.codeHash,
      );
      execSql(
        this.sql,
        "INSERT INTO mobile_tokens (token_id, token_sha256, account_id, library_id, scope, label, created_at_ms, last_used_at_ms, revoked_at_ms) VALUES (?, ?, ?, ?, 'read', ?, ?, NULL, NULL)",
        body.tokenId,
        body.qmSha256,
        account.account_id,
        account.library_id,
        label,
        nowMs,
      );
      return {
        ok: true,
        tokenId: body.tokenId,
        accountId: account.account_id,
        libraryId: account.library_id,
        scope: "read",
        createdAtMs: nowMs,
      };
    });
  }

  authorizeMobile(body) {
    if (!body || !isSha256Hex(body.qmSha256) || !isSafeInteger(body.nowMs)) {
      return { ok: false, reason: "unauthorized" };
    }
    const account = queryRows(this.sql, "SELECT account_id, library_id FROM account WHERE id = 1")[0];
    if (!account) return { ok: false, reason: "unauthorized" };
    const row = queryRows(
      this.sql,
      "SELECT token_id, token_sha256, account_id, library_id, scope, revoked_at_ms FROM mobile_tokens WHERE token_sha256 = ?",
      body.qmSha256,
    )[0];
    if (!row || !constantTimeEqual(body.qmSha256, row.token_sha256)) {
      return { ok: false, reason: "unauthorized" };
    }
    if (row.revoked_at_ms !== null && row.revoked_at_ms !== undefined) {
      return { ok: false, reason: "token_revoked" };
    }
    // 按库绑定复核：凭据必须与账号当前库一致，且 scope 只能是 read。
    if (
      row.scope !== "read"
      || row.account_id !== account.account_id
      || row.library_id !== account.library_id
    ) {
      return { ok: false, reason: "unauthorized" };
    }
    withTransaction(this.storage, () => {
      execSql(
        this.sql,
        "UPDATE mobile_tokens SET last_used_at_ms = ? WHERE token_id = ? AND (last_used_at_ms IS NULL OR last_used_at_ms < ?)",
        body.nowMs,
        row.token_id,
        body.nowMs,
      );
    });
    return {
      ok: true,
      accountId: row.account_id,
      libraryId: row.library_id,
      tokenId: row.token_id,
      scope: row.scope,
    };
  }

  listMobileTokens() {
    const rows = queryRows(
      this.sql,
      "SELECT token_id, scope, label, created_at_ms, last_used_at_ms, revoked_at_ms FROM mobile_tokens ORDER BY created_at_ms DESC, token_id ASC",
    );
    return {
      ok: true,
      tokens: rows.map((row) => ({
        token_id: row.token_id,
        scope: row.scope,
        label: row.label ?? null,
        created_at_ms: Number(row.created_at_ms),
        last_used_at_ms: row.last_used_at_ms === null || row.last_used_at_ms === undefined
          ? null
          : Number(row.last_used_at_ms),
        revoked: row.revoked_at_ms !== null && row.revoked_at_ms !== undefined,
        revoked_at_ms: row.revoked_at_ms === null || row.revoked_at_ms === undefined
          ? null
          : Number(row.revoked_at_ms),
      })),
    };
  }

  revokeMobileToken(body) {
    if (!body || typeof body.tokenId !== "string" || !MOBILE_TOKEN_ID_RE.test(body.tokenId)) {
      return { ok: false, reason: "token_not_found" };
    }
    if (!isSafeInteger(body.nowMs)) return { ok: false, reason: "invalid_request" };
    return withTransaction(this.storage, () => {
      const row = queryRows(
        this.sql,
        "SELECT token_id, revoked_at_ms FROM mobile_tokens WHERE token_id = ?",
        body.tokenId,
      )[0];
      if (!row) return { ok: false, reason: "token_not_found" };
      if (row.revoked_at_ms !== null && row.revoked_at_ms !== undefined) {
        return { ok: true, tokenId: row.token_id, revokedAtMs: Number(row.revoked_at_ms), alreadyRevoked: true };
      }
      execSql(
        this.sql,
        "UPDATE mobile_tokens SET revoked_at_ms = ? WHERE token_id = ? AND revoked_at_ms IS NULL",
        body.nowMs,
        body.tokenId,
      );
      return { ok: true, tokenId: row.token_id, revokedAtMs: body.nowMs, alreadyRevoked: false };
    });
  }

  reserveObject(body) {
    if (
      !body
      || !isObjectKey(body.objectKey)
      || !isSafeInteger(body.sizeBytes) || body.sizeBytes < 0
      || !isSafeInteger(body.limitBytes) || body.limitBytes < 0
      || !isSafeInteger(body.nowMs)
    ) {
      return { ok: false, reason: "invalid_request" };
    }
    return withTransaction(this.storage, () => {
      const usedRow = queryRows(
        this.sql,
        "SELECT COALESCE(SUM(size_bytes), 0) AS used FROM objects",
      )[0];
      const used = Number(usedRow?.used ?? 0);
      const existing = queryRows(
        this.sql,
        "SELECT size_bytes FROM objects WHERE object_key = ?",
        body.objectKey,
      )[0];
      if (existing) {
        return { ok: true, already: true, created: false, usedBytes: used };
      }
      if (used + body.sizeBytes > body.limitBytes) {
        return {
          ok: false,
          reason: "quota_exceeded",
          usedBytes: used,
          limitBytes: body.limitBytes,
        };
      }
      execSql(
        this.sql,
        "INSERT INTO objects (object_key, size_bytes, stored_at_ms) VALUES (?, ?, ?)",
        body.objectKey,
        body.sizeBytes,
        body.nowMs,
      );
      return {
        ok: true,
        already: false,
        created: true,
        usedBytes: used + body.sizeBytes,
      };
    });
  }

  releaseObject(body) {
    if (!body || !isObjectKey(body.objectKey)) {
      return { ok: false, reason: "invalid_request" };
    }
    return withTransaction(this.storage, () => {
      const existing = queryRows(
        this.sql,
        "SELECT size_bytes FROM objects WHERE object_key = ?",
        body.objectKey,
      )[0];
      if (existing) {
        execSql(this.sql, "DELETE FROM objects WHERE object_key = ?", body.objectKey);
      }
      const usedRow = queryRows(
        this.sql,
        "SELECT COALESCE(SUM(size_bytes), 0) AS used FROM objects",
      )[0];
      return { ok: true, released: Boolean(existing), usedBytes: Number(usedRow?.used ?? 0) };
    });
  }
}
