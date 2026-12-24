// 零依赖测试脚手架：真实 SQLite 驱动 D1 / Durable Object / Blobs，Fake R2 存内存。
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { createWorker } from "../src/index.js";
import { AccountDO } from "../src/account.js";
import { LibraryDO } from "../src/head.js";
import { BlobsDO } from "../src/blobs.js";
import { sha256Hex } from "../src/auth.js";
import {
  canonicalCommitText,
  canonicalHeadText,
  canonicalTreeText,
  validateHeadObject,
} from "../src/objects.js";

const MIGRATION_SQL = readFileSync(new URL("../migrations/0001_init.sql", import.meta.url), "utf8");

export const TEST_SETUP_TOKEN = "test-setup-token-0123456789abcdef0123456789abcdef";
export const TEST_NOW = 1_700_000_000_000;

function normalizeParams(params) {
  return params.map((value) => {
    if (value instanceof Uint8Array && !(value instanceof Buffer)) {
      return Buffer.from(value.buffer, value.byteOffset, value.byteLength);
    }
    return value;
  });
}

function runStatement(db, sql, params) {
  const trimmed = sql.trim();
  const statement = db.prepare(sql);
  const isRead = /^(SELECT|WITH|PRAGMA)\b/i.test(trimmed) || /\bRETURNING\b/i.test(trimmed);
  if (isRead) return statement.all(...normalizeParams(params));
  statement.run(...normalizeParams(params));
  return [];
}

export class FakeSqlStorage {
  constructor() {
    this.db = new DatabaseSync(":memory:");
    this.sql = {
      exec: (query, ...params) => runStatement(this.db, query, params),
    };
  }

  transactionSync(fn) {
    this.db.exec("BEGIN IMMEDIATE");
    try {
      const result = fn();
      this.db.exec("COMMIT");
      return result;
    } catch (error) {
      try {
        this.db.exec("ROLLBACK");
      } catch {
        // 忽略回滚失败。
      }
      throw error;
    }
  }

  rows(sql, ...params) {
    return this.db.prepare(sql).all(...normalizeParams(params));
  }

  scalarStrings() {
    const tables = this.db
      .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
      .all();
    const values = [];
    const visit = (value) => {
      if (typeof value === "string") values.push(value);
      else if (value instanceof Uint8Array) values.push(Buffer.from(value).toString("utf8"));
    };
    for (const table of tables) {
      const rows = this.db.prepare(`SELECT * FROM "${table.name}"`).all();
      for (const row of rows) {
        for (const value of Object.values(row)) visit(value);
      }
    }
    return values;
  }
}

export class FakeD1 {
  constructor() {
    this.db = new DatabaseSync(":memory:");
    this.db.exec(MIGRATION_SQL);
  }

  prepare(query) {
    const owner = this;
    const make = (params) => ({
      bind(...values) {
        return make(values);
      },
      async run() {
        const info = owner.db.prepare(query).run(...normalizeParams(params));
        return { success: true, meta: { changes: Number(info.changes) } };
      },
      async first(column) {
        const row = owner.db.prepare(query).get(...normalizeParams(params));
        if (!row) return null;
        return column ? row[column] ?? null : row;
      },
      async all() {
        return { success: true, results: owner.db.prepare(query).all(...normalizeParams(params)) };
      },
    });
    return make([]);
  }

  rows(sql, ...params) {
    return this.db.prepare(sql).all(...normalizeParams(params));
  }
}

export class FakeR2 {
  constructor() {
    this.objects = new Map();
  }

  async head(key) {
    const bytes = this.objects.get(key);
    return bytes ? { size: bytes.length } : null;
  }

  async get(key) {
    const bytes = this.objects.get(key);
    if (!bytes) return null;
    const copy = bytes.slice();
    return {
      size: copy.length,
      async arrayBuffer() {
        return copy.buffer.slice(copy.byteOffset, copy.byteOffset + copy.byteLength);
      },
    };
  }

  async put(key, value) {
    const bytes = value instanceof Uint8Array
      ? value.slice()
      : new Uint8Array(value);
    this.objects.set(key, bytes);
    return { key, size: bytes.length };
  }

  async delete(key) {
    this.objects.delete(key);
  }
}

export class FakeNamespace {
  constructor(DOClass, getEnv) {
    this.DOClass = DOClass;
    this.getEnv = getEnv;
    this.instances = new Map();
  }

  idFromName(name) {
    return { name: String(name) };
  }

  get(id) {
    const name = typeof id === "string" ? id : id.name;
    let entry = this.instances.get(name);
    if (!entry) {
      const storage = new FakeSqlStorage();
      const instance = new this.DOClass({ storage }, this.getEnv());
      entry = { instance, storage };
      this.instances.set(name, entry);
    }
    return {
      fetch: (request) => entry.instance.fetch(request),
      entry,
    };
  }

  entry(name) {
    return this.instances.get(name) ?? null;
  }

  allStorages() {
    return [...this.instances.entries()].map(([name, entry]) => ({ name, storage: entry.storage }));
  }
}

export function createHarness(options = {}) {
  const env = {
    QUOTA_DO_BYTES: options.quotaDo ?? 4294967296,
    QUOTA_R2_BYTES: options.quotaR2 ?? 9663676416,
  };
  if (options.setupToken !== null) {
    env.SETUP_TOKEN = options.setupToken ?? TEST_SETUP_TOKEN;
  }
  env.DB = new FakeD1();
  if (options.mode === "r2") env.R2_BUCKET = new FakeR2();
  const getEnv = () => env;
  env.ACCOUNT = new FakeNamespace(AccountDO, getEnv);
  env.LIBRARY = new FakeNamespace(LibraryDO, getEnv);
  env.BLOBS = new FakeNamespace(BlobsDO, getEnv);
  let clock = options.now ?? TEST_NOW;
  const worker = createWorker({ now: () => clock });
  return {
    env,
    worker,
    now: () => clock,
    setNow(value) {
      clock = value;
    },
    advance(ms) {
      clock += ms;
    },
    async call(method, path, callOptions = {}) {
      const headers = { ...(callOptions.headers ?? {}) };
      if (callOptions.token) headers.authorization = `Bearer ${callOptions.token}`;
      let body;
      if (callOptions.json !== undefined) {
        headers["content-type"] = "application/json";
        body = JSON.stringify(callOptions.json);
      } else if (callOptions.body !== undefined) {
        body = callOptions.body;
      }
      const request = new Request(`https://sync.example${path}`, {
        method,
        headers,
        body: method === "GET" || method === "HEAD" ? undefined : body,
      });
      return worker.fetch(request, env, {});
    },
    async setup() {
      const response = await this.call("POST", "/v1/setup", {
        headers: { "x-setup-token": env.SETUP_TOKEN },
      });
      const text = await response.text();
      const data = text ? JSON.parse(text) : null;
      return { response, text, data, key: data?.connection_key };
    },
    allStorages() {
      return [
        ...env.ACCOUNT.allStorages(),
        ...env.LIBRARY.allStorages(),
        ...env.BLOBS.allStorages(),
      ];
    },
    storedStrings() {
      return this.allStorages().flatMap(({ storage }) => storage.scalarStrings());
    },
  };
}

export async function readJson(response) {
  const text = await response.text();
  return { text, json: text ? JSON.parse(text) : null };
}

export async function setupHarness(options = {}) {
  const harness = createHarness(options);
  const result = await harness.setup();
  harness.key = result.key;
  harness.setupResult = result;
  return harness;
}

export async function makeTree(entries) {
  const tree = { v: 1, entries };
  const text = canonicalTreeText(tree);
  const bytes = new TextEncoder().encode(text);
  return { value: tree, text, bytes, sha: await sha256Hex(bytes) };
}

export async function makeCommit(options) {
  const commit = {
    v: 1,
    seq: options.seq,
    tree: options.tree,
    parents: options.parents ?? [],
    device: options.device ?? "alice-device",
    device_name: options.deviceName ?? "Alice 的电脑",
    time_ms: options.timeMs ?? TEST_NOW,
    message: options.message ?? "测试提交",
    enc: "none",
    app: "fullfold/0.1.10",
    format: 1,
  };
  const text = canonicalCommitText(commit);
  const bytes = new TextEncoder().encode(text);
  return { value: commit, text, bytes, sha: await sha256Hex(bytes) };
}

export function makeHead(options) {
  const head = {
    v: 1,
    seq: options.seq,
    commit: options.commit,
    head_id: options.headId,
    updated_ms: options.updatedMs ?? TEST_NOW,
    device: options.device ?? "alice-device",
  };
  if (!validateHeadObject(head)) throw new Error("invalid test head");
  return { value: head, text: canonicalHeadText(head) };
}

export async function putObject(harness, kind, sha, bytes, token = harness.key, headers = {}) {
  const response = await harness.call("PUT", `/v1/objects/${kind}/${sha}`, {
    token,
    body: bytes,
    headers,
  });
  const text = await response.text();
  return { response, text, json: text ? JSON.parse(text) : null };
}

export function accountIdOf(harness) {
  return harness.env.ACCOUNT.entry("main").storage
    .rows("SELECT account_id FROM account WHERE id = 1")[0].account_id;
}

export async function rawPutObject(harness, kind, sha, bytes) {
  const accountId = accountIdOf(harness);
  if (harness.env.R2_BUCKET) {
    await harness.env.R2_BUCKET.put(`accounts/${accountId}/objects/${kind}/${sha}`, bytes);
    return;
  }
  const stub = harness.env.BLOBS.get(harness.env.BLOBS.idFromName(accountId));
  const response = await stub.fetch(new Request(`https://blobs.internal/${kind}/${sha}`, {
    method: "PUT",
    body: bytes,
  }));
  if (response.status !== 200 && response.status !== 201) throw new Error("raw put failed");
}

export async function seedRootCommit(harness, options = {}) {
  const tree = await makeTree(options.entries ?? [
    {
      path: "a.txt",
      sha: await sha256Hex("A"),
      size: 1,
      chunked: false,
    },
  ]);
  const treePut = await putObject(harness, "t", tree.sha, tree.bytes);
  if (treePut.response.status !== 201) throw new Error("tree upload failed");
  const commit = await makeCommit({
    seq: 1,
    tree: tree.sha,
    parents: [],
    message: options.message ?? "首次同步",
  });
  const commitPut = await putObject(harness, "m", commit.sha, commit.bytes);
  if (commitPut.response.status !== 201) throw new Error("commit upload failed");
  const head = makeHead({ seq: 1, commit: commit.sha, headId: "head-1" });
  const response = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: head.value, expected_etag: null },
  });
  const result = await readJson(response);
  if (response.status !== 200) throw new Error(`root head seed failed: ${result.text}`);
  return { tree, commit, head, response, result };
}
