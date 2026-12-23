import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import {
  createHarness,
  setupHarness,
  readJson,
  TEST_NOW,
  TEST_SETUP_TOKEN,
} from "./helpers.js";
import {
  canonicalCommitText,
  canonicalFileIndexText,
  canonicalHeadText,
  canonicalTreeText,
  validateHeadObject,
  validateObjectEnvelope,
} from "../src/objects.js";
import {
  constantTimeEqual,
  deriveConnectionKey,
  parseAuthorizationHeader,
  parseBearerToken,
  sha256Hex,
} from "../src/auth.js";
import {
  ERROR_SPEC,
  LIMITS,
  OBJECT_PREFIXES,
  PAIRING_SPEC,
  PROTOCOL_ID,
  PROTOCOL_SPEC,
  QUOTA_SPEC,
  SERVICE_NAME,
} from "../src/constants.js";
import { errorResponse } from "../src/errors.js";

const VECTORS = JSON.parse(
  readFileSync(new URL("../shared/vectors.json", import.meta.url), "utf8"),
);
const PROTOCOL = JSON.parse(
  readFileSync(new URL("../shared/protocol.json", import.meta.url), "utf8"),
);

test("shared/protocol.json 常量与代码/Rust 协议一致", () => {
  assert.equal(PROTOCOL_ID, "fullfold-sync/1");
  assert.equal(SERVICE_NAME, "fullfold-cloud-sync");
  assert.equal(PROTOCOL_SPEC.protocol, PROTOCOL_ID);
  assert.equal(PROTOCOL.object_version, 1);
  assert.equal(PROTOCOL.commit_format, 1);
  assert.equal(PROTOCOL.commit_app, "fullfold/0.1.10");
  assert.equal(LIMITS.chunk_threshold_bytes, 33554432);
  assert.equal(LIMITS.chunk_size_bytes, 8388608);
  assert.equal(LIMITS.max_file_bytes, 1073741824);
  assert.equal(LIMITS.max_upload_batch_bytes, 33554432);
  assert.equal(LIMITS.max_upload_objects, 64);
  assert.deepEqual(OBJECT_PREFIXES, {
    blob: "o",
    chunk: "c",
    file_index: "i",
    tree: "t",
    commit: "m",
  });
  assert.equal(PAIRING_SPEC.pairing_code_ttl_ms, 600000);
  assert.equal(PAIRING_SPEC.max_active_codes_per_account, 8);
  assert.equal(PAIRING_SPEC.single_use, true);
  assert.equal(QUOTA_SPEC.default_do_bytes, 4294967296);
  assert.equal(QUOTA_SPEC.default_r2_bytes, 9663676416);
  assert.equal(ERROR_SPEC.quota_exceeded.status, 507);
  assert.equal(ERROR_SPEC.conflict.status, 409);
  assert.equal(ERROR_SPEC.invalid_head.status, 422);
  assert.equal(ERROR_SPEC.invalid_parent.status, 409);
  assert.equal(ERROR_SPEC.too_large.status, 413);
  assert.equal(ERROR_SPEC.unauthorized.status, 401);
  assert.equal(VECTORS.protocol, PROTOCOL.protocol);
});

test("跨语言测试向量：哈希、对象键、规范 JSON 字节全部重算一致", async () => {
  for (const vector of VECTORS.sha256) {
    assert.equal(await sha256Hex(vector.input_utf8), vector.sha256, vector.name);
  }
  for (const vector of VECTORS.object_keys) {
    assert.equal(vector.prefix, PROTOCOL.object_keys.prefixes[{
      o: "blob",
      c: "chunk",
      i: "file_index",
      t: "tree",
      m: "commit",
    }[vector.kind]], vector.kind);
    assert.equal(vector.path, `${vector.prefix}/${vector.key_sha256}`);
  }
  for (const object of VECTORS.objects) {
    if (object.kind === "o" || object.kind === "c") {
      const bytes = new TextEncoder().encode(object.bytes_utf8);
      const hex = Buffer.from(bytes).toString("hex");
      assert.equal(hex, object.canonical_bytes_hex, object.name);
      assert.equal(await sha256Hex(bytes), object.key_sha256, object.name);
      assert.equal(object.object_key, `${object.kind}/${object.key_sha256}`);
      assert.equal(object.canonical_sha256, object.key_sha256);
      assert.equal((await validateObjectEnvelope(object.kind, object.key_sha256, bytes)).ok, true);
      continue;
    }
    if (object.kind === "head") {
      assert.equal(validateHeadObject(object.value), true, object.name);
      const text = canonicalHeadText(object.value);
      assert.equal(text, object.canonical_json, object.name);
      assert.equal(Buffer.from(text, "utf8").toString("hex"), object.canonical_bytes_hex, object.name);
      assert.equal(await sha256Hex(text), object.canonical_sha256, object.name);
      continue;
    }
    const expectedText = object.kind === "i"
      ? canonicalFileIndexText(object.value)
      : object.kind === "t"
        ? canonicalTreeText(object.value)
        : canonicalCommitText(object.value);
    assert.equal(expectedText, object.canonical_json, object.name);
    const bytes = new TextEncoder().encode(expectedText);
    assert.equal(Buffer.from(bytes).toString("hex"), object.canonical_bytes_hex, object.name);
    assert.equal(await sha256Hex(bytes), object.canonical_sha256, object.name);
    assert.equal(object.object_key, `${object.kind}/${object.key_sha256}`);
    assert.equal((await validateObjectEnvelope(object.kind, object.key_sha256, bytes)).ok, true, object.name);
    if (object.kind !== "i") {
      assert.equal(await sha256Hex(bytes), object.key_sha256, object.name);
    } else {
      assert.equal(object.value.sha256, object.key_sha256, object.name);
      assert.notEqual(object.canonical_sha256, object.key_sha256, object.name);
      assert.ok(object.value.size > LIMITS.chunk_threshold_bytes);
    }
  }
});

test("错误分类样例与协议错误表/客户端人话一致", () => {
  assert.equal(VECTORS.error_classification.backend, "self_hosted");
  for (const sample of VECTORS.error_classification.samples) {
    const spec = ERROR_SPEC[sample.code];
    assert.ok(spec, sample.code);
    assert.equal(spec.status, sample.http_status, sample.code);
    assert.equal(typeof sample.message, "string");
    assert.ok(sample.message.length > 0);
    const response = errorResponse(sample.code);
    assert.equal(response.status, sample.http_status);
    if (sample.retryable) {
      assert.ok(["RateLimited", "Conflict", "Server", "Network"].includes(sample.expected_kind));
    } else {
      assert.ok(!["RateLimited", "Conflict", "Server", "Network"].includes(sample.expected_kind));
    }
  }
});

test("Basic/Bearer 解析、恒定时间比较与 qk_ 派生", async () => {
  assert.deepEqual(parseAuthorizationHeader("Bearer qk_abc"), { scheme: "bearer", token: "qk_abc" });
  assert.deepEqual(parseAuthorizationHeader(`Basic ${btoa("alice:p@ss")}`), {
    scheme: "basic",
    username: "alice",
    password: "p@ss",
  });
  assert.equal(parseAuthorizationHeader("Bearer"), null);
  assert.equal(parseAuthorizationHeader("Basic !!!"), null);
  assert.equal(parseBearerToken(`Basic ${btoa("alice:p@ss")}`), null);
  assert.equal(parseBearerToken("bearer qk_abc"), "qk_abc");
  assert.equal(constantTimeEqual("same", "same"), true);
  assert.equal(constantTimeEqual("same", "samf"), false);
  assert.equal(constantTimeEqual("short", "longer"), false);
  const k1 = await deriveConnectionKey(TEST_SETUP_TOKEN, "acct_alice");
  const k2 = await deriveConnectionKey(TEST_SETUP_TOKEN, "acct_alice");
  const k3 = await deriveConnectionKey(TEST_SETUP_TOKEN, "acct_bob");
  const k4 = await deriveConnectionKey("another-setup-token", "acct_alice");
  assert.equal(k1, k2);
  assert.match(k1, /^qk_[A-Za-z0-9_-]{43}$/);
  assert.notEqual(k1, k3);
  assert.notEqual(k1, k4);
});

test("源码静态无 console 日志，也不依赖 IP/UA 字段", () => {
  const srcDir = new URL("../src/", import.meta.url);
  const files = readdirSync(srcDir).filter((name) => name.endsWith(".js"));
  assert.ok(files.length >= 7);
  for (const name of files) {
    const source = readFileSync(new URL(name, srcDir), "utf8");
    assert.ok(!/console\s*\./.test(source), `${name} 不得写 console`);
    assert.ok(!/cf-connecting-ip/i.test(source), `${name} 不得读取客户端 IP`);
    assert.ok(!/x-forwarded-for/i.test(source), `${name} 不得读取转发 IP`);
  }
});

test("运行期不持久化 IP/UA/密钥明文/配对码明文", async () => {
  const harness = await setupHarness();
  const headers = {
    "cf-connecting-ip": "203.0.113.7",
    "x-forwarded-for": "203.0.113.8",
    "user-agent": "FullfoldSecretUA/1.0",
  };
  const codeRes = await harness.call("POST", "/v1/pairing-codes", {
    token: harness.key,
    headers,
  });
  const code = (await readJson(codeRes)).json.code;
  const pairRes = await harness.call("POST", "/v1/pair", {
    json: { code },
    headers,
  });
  assert.equal(pairRes.status, 200);
  assert.equal((await readJson(pairRes)).json.connection_key, harness.key);

  const stored = harness.storedStrings();
  for (const secret of [harness.key, code, TEST_SETUP_TOKEN, "203.0.113.7", "203.0.113.8", "FullfoldSecretUA/1.0"]) {
    assert.ok(stored.every((value) => !value.includes(secret)), `不应持久化 ${secret}`);
  }
  assert.ok(stored.every((value) => !value.includes("qk_")));
  assert.ok(stored.every((value) => !value.includes("qp_")));
  assert.ok(stored.includes(await sha256Hex(harness.key)));
  assert.ok(stored.includes(await sha256Hex(code)));
});

test("固定错误体不泄露内部细节与输入密钥/配对码", async () => {
  const harness = await setupHarness();
  const secret = "qk_secret-input-should-not-echo";
  const unauthorized = await harness.call("PUT", "/v1/head", {
    token: secret,
    json: { head: {}, expected_etag: null },
  });
  const unauthorizedBody = await readJson(unauthorized);
  assert.deepEqual(unauthorizedBody.json, { error: { code: "unauthorized", message: "unauthorized" } });
  assert.ok(!unauthorizedBody.text.includes(secret));

  const badPairCode = `qp_${"B".repeat(32)}`;
  const badPair = await harness.call("POST", "/v1/pair", { json: { code: badPairCode } });
  const badPairBody = await readJson(badPair);
  assert.deepEqual(badPairBody.json, { error: { code: "pair_invalid", message: "pair invalid" } });
  assert.ok(!badPairBody.text.includes(badPairCode));

  const conflict = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: {
      head: {
        v: 1,
        seq: 1,
        commit: "a".repeat(64),
        head_id: "head-x",
        updated_ms: TEST_NOW,
        device: "alice-device",
      },
      expected_etag: null,
    },
  });
  const conflictBody = await readJson(conflict);
  assert.equal(conflict.status, 422);
  assert.deepEqual(Object.keys(conflictBody.json), ["error"]);
  assert.deepEqual(Object.keys(conflictBody.json.error).sort(), ["code", "message"]);
  assert.equal(conflictBody.json.error.code, "invalid_head");

  const missingBinding = await setupHarness({ mode: "do" });
  delete missingBinding.env.BLOBS;
  const sha = await sha256Hex("x");
  const broken = await missingBinding.call("PUT", `/v1/objects/o/${sha}`, {
    token: missingBinding.key,
    body: new TextEncoder().encode("x"),
  });
  const brokenBody = await readJson(broken);
  assert.equal(broken.status, 500);
  assert.deepEqual(brokenBody.json, { error: { code: "storage_error", message: "storage error" } });
});

test("错误响应均为紧凑 JSON 且错误码固定", async () => {
  const harness = createHarness();
  const response = await harness.call("GET", "/v1/head", { token: "qk_wrong" });
  const { text, json } = await readJson(response);
  assert.equal(text, JSON.stringify(json));
  assert.ok(!/\s/.test(text));
  assert.equal(response.headers.get("content-type"), "application/json; charset=utf-8");
  assert.equal(response.headers.get("cache-control"), "no-store");
});
