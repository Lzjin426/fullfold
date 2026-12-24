// Catalog（轻量目录）+ 手机只读凭据 qm_ 契约测试；含旧桌面流程回归与脱敏检查。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  setupHarness,
  readJson,
  putObject,
  seedRootCommit,
  TEST_NOW,
  TEST_SETUP_TOKEN,
} from "./helpers.js";
import { sha256Hex } from "../src/auth.js";
import {
  canonicalCatalogManifestText,
  canonicalCatalogShardText,
  catalogManifestEtag,
  validateCatalogManifest,
  validateCatalogShard,
} from "../src/catalog.js";
import {
  generateMobileToken,
  generateMobileTokenId,
  isMobileReadonlyAllowed,
  isMobileTokenFormat,
  isMobileTokenIdFormat,
} from "../src/mobile.js";
import { CATALOG_SPEC, ERROR_SPEC, MOBILE_SPEC, PROTOCOL_SPEC } from "../src/constants.js";

const VECTORS = JSON.parse(
  readFileSync(new URL("../shared/vectors.json", import.meta.url), "utf8"),
);

async function libraryIdOf(harness) {
  return harness.env.ACCOUNT.entry("main").storage
    .rows("SELECT library_id FROM account WHERE id = 1")[0].library_id;
}

async function issuePairingCode(harness) {
  const response = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
  const { json } = await readJson(response);
  assert.equal(response.status, 201);
  assert.match(json.code, /^qp_[A-Za-z0-9_-]+$/);
  return json.code;
}

async function pairWithMobile(harness, code, extra = {}) {
  return harness.call("POST", "/v1/mobile/pair", { json: { code, ...extra } });
}

async function issueMobileToken(harness, extra = {}) {
  const code = await issuePairingCode(harness);
  const response = await pairWithMobile(harness, code, extra);
  const { json, text } = await readJson(response);
  assert.equal(response.status, 201, text);
  return json;
}

function buildManifest(libraryId, overrides = {}) {
  return {
    v: 1,
    library_id: libraryId,
    item_count: 2,
    generated_at_ms: TEST_NOW,
    shards: [{ sha256: "c".repeat(64), bytes: 100 }],
    ...overrides,
  };
}

async function assertError(response, status, code) {
  const { json, text } = await readJson(response);
  assert.equal(response.status, status, text);
  assert.equal(json.error.code, code, text);
  assert.equal(typeof json.error.message, "string");
  return { json, text };
}

test("协议常量与向量：catalog/mobile 契约与既有键值兼容", async () => {
  assert.equal(PROTOCOL_SPEC.catalog.version, 1);
  assert.equal(PROTOCOL_SPEC.catalog.manifest_path, "catalog/manifest.json");
  assert.deepEqual(PROTOCOL_SPEC.catalog.manifest_fields, [
    "v",
    "library_id",
    "item_count",
    "generated_at_ms",
    "shards",
  ]);
  assert.equal(CATALOG_SPEC.shard_object_prefix, "o");
  assert.equal(MOBILE_SPEC.token_prefix, "qm_");
  assert.equal(MOBILE_SPEC.scope, "read");
  for (const [code, status] of [
    ["token_revoked", 401],
    ["pair_used", 401],
    ["forbidden_readonly", 403],
    ["no_catalog", 404],
    ["token_not_found", 404],
    ["invalid_catalog", 422],
    ["too_many_mobile_tokens", 429],
  ]) {
    assert.equal(ERROR_SPEC[code].status, status, code);
  }
  assert.ok(isMobileTokenFormat(generateMobileToken()));
  assert.ok(isMobileTokenIdFormat(generateMobileTokenId()));

  // 向量：既有 objects/sha256 向量未变，新增 catalog 向量可重算。
  assert.equal(VECTORS.objects.length >= 6, true);
  const vector = VECTORS.catalog;
  assert.equal(vector.version, 1);
  assert.equal(validateCatalogShard(vector.shard_value, "lib_alice"), true);
  assert.equal(canonicalCatalogShardText(vector.shard_value), vector.shard_canonical_json);
  const shardBytes = new TextEncoder().encode(vector.shard_canonical_json);
  assert.equal(shardBytes.length, vector.shard_canonical_bytes);
  assert.equal(await sha256Hex(shardBytes), vector.shard_sha256);
  assert.equal(vector.shard_object_key, `o/${vector.shard_sha256}`);
  assert.equal(validateCatalogManifest(vector.manifest_value, "lib_alice"), true);
  assert.equal(canonicalCatalogManifestText(vector.manifest_value), vector.manifest_canonical_json);
  assert.equal(await catalogManifestEtag(vector.manifest_value), vector.manifest_etag);
  assert.equal(vector.manifest_etag, vector.manifest_canonical_sha256);
  assert.equal(vector.manifest_path, PROTOCOL_SPEC.catalog.manifest_path);
});

test("catalog 分片校验：形状、排序、预览与库绑定", () => {
  const base = structuredClone(VECTORS.catalog.shard_value);
  assert.equal(validateCatalogShard(base, "lib_alice"), true);
  assert.equal(validateCatalogShard(base, "lib_bob"), false);
  assert.equal(validateCatalogShard({ ...base, v: 2 }, "lib_alice"), false);
  assert.equal(validateCatalogShard({ ...base, extra: true }, "lib_alice"), false);
  assert.equal(validateCatalogShard({ ...base, items: base.items.slice().reverse() }, "lib_alice"), false);

  const badPreview = structuredClone(base);
  badPreview.items[0].preview.format = "gif";
  assert.equal(validateCatalogShard(badPreview, "lib_alice"), false);
  const badPreviewFields = structuredClone(base);
  badPreviewFields.items[0].preview.extra = 1;
  assert.equal(validateCatalogShard(badPreviewFields, "lib_alice"), false);
  const badKind = structuredClone(base);
  badKind.items[0].kind = "folder";
  assert.equal(validateCatalogShard(badKind, "lib_alice"), false);
  const dupItem = structuredClone(base);
  dupItem.items[1].id = dupItem.items[0].id;
  assert.equal(validateCatalogShard(dupItem, "lib_alice"), false);
  const badStatus = structuredClone(base);
  badStatus.items[0].status = "trashed";
  assert.equal(validateCatalogShard(badStatus, "lib_alice"), false);
});

test("qm_ 手机凭据兑换：一次性、过期、已用、无效码与旧 /v1/pair 隔离", async () => {
  const harness = await setupHarness();
  const libraryId = await libraryIdOf(harness);

  const code = await issuePairingCode(harness);
  const pairedRes = await pairWithMobile(harness, code, { label: "Alice 的手机" });
  const paired = { response: pairedRes, json: (await readJson(pairedRes)).json };
  assert.equal(paired.response.status, 201);
  assert.match(paired.json.token, /^qm_[A-Za-z0-9_-]{43}$/);
  assert.match(paired.json.token_id, /^mt_[A-Za-z0-9_-]{22}$/);
  assert.equal(paired.json.scope, "read");
  assert.equal(paired.json.library_id, libraryId);
  assert.equal(paired.json.created_at_ms, TEST_NOW);
  const token = paired.json.token;

  // 同一配对码已用：手机端明确 pair_used；旧桌面 /v1/pair 保持 pair_invalid。
  const reused = await pairWithMobile(harness, code);
  await assertError(reused, 401, "pair_used");
  const desktopReuse = await harness.call("POST", "/v1/pair", { json: { code } });
  await assertError(desktopReuse, 401, "pair_invalid");

  // 无效码。
  const invalid = await pairWithMobile(harness, `qp_${"B".repeat(32)}`);
  await assertError(invalid, 401, "pair_invalid");

  // 过期码：未使用的短码过期返回 pair_expired（旧桌面同样语义）。
  const expiringCode = await issuePairingCode(harness);
  harness.advance(600000);
  const expired = await pairWithMobile(harness, expiringCode);
  await assertError(expired, 401, "pair_expired");
  const desktopExpired = await harness.call("POST", "/v1/pair", { json: { code: expiringCode } });
  await assertError(desktopExpired, 401, "pair_expired");

  // 桌面 /v1/pair 消费后，手机端拿同一码应报 pair_used，而非重复签发。
  const sharedCode = await issuePairingCode(harness);
  const desktopPair = await harness.call("POST", "/v1/pair", { json: { code: sharedCode } });
  assert.equal(desktopPair.status, 200);
  assert.equal((await readJson(desktopPair)).json.connection_key, harness.key);
  const afterDesktop = await pairWithMobile(harness, sharedCode);
  await assertError(afterDesktop, 401, "pair_used");

  // 手机兑换不改变桌面 qk_ 与配对结果。
  const desktopCode2 = await issuePairingCode(harness);
  const desktopPair2 = await harness.call("POST", "/v1/pair", { json: { code: desktopCode2 } });
  assert.equal(desktopPair2.status, 200);
  assert.equal((await readJson(desktopPair2)).json.connection_key, harness.key);

  // 请求体校验。
  await assertError(
    await harness.call("POST", "/v1/mobile/pair", { json: { code, extra: 1 } }),
    400,
    "invalid_request",
  );
  await assertError(
    await harness.call("POST", "/v1/mobile/pair", { json: { code, label: "x".repeat(65) } }),
    400,
    "invalid_request",
  );

  // 令牌元数据列表：只返回元数据，不返回明文/哈希；last_used_at 初始为 null。
  const listRes = await harness.call("GET", "/v1/mobile/tokens", { token: harness.key });
  const list = await readJson(listRes);
  assert.equal(listRes.status, 200);
  assert.equal(list.json.tokens.length, 1);
  const meta = list.json.tokens[0];
  assert.deepEqual(Object.keys(meta).sort(), [
    "created_at_ms",
    "label",
    "last_used_at_ms",
    "revoked",
    "revoked_at_ms",
    "scope",
    "token_id",
  ]);
  assert.equal(meta.token_id, paired.json.token_id);
  assert.equal(meta.label, "Alice 的手机");
  assert.equal(meta.scope, "read");
  assert.equal(meta.created_at_ms, TEST_NOW);
  assert.equal(meta.last_used_at_ms, null);
  assert.equal(meta.revoked, false);
  assert.equal(meta.revoked_at_ms, null);
  assert.ok(!list.text.includes(token));
  assert.ok(!list.text.includes(await sha256Hex(token)));
  assert.ok(!list.text.includes("token_sha256"));
});

test("qm_ 服务端只存哈希、不落明文，存储不含 qm_/qk_/SETUP_TOKEN", async () => {
  const harness = await setupHarness();
  const code = await issuePairingCode(harness);
  const pairRes = await pairWithMobile(harness, code);
  const pairBody = await readJson(pairRes);
  assert.equal(pairRes.status, 201, pairBody.text);
  const token = pairBody.json.token;

  const stored = harness.storedStrings();
  for (const secret of [token, code, harness.key, TEST_SETUP_TOKEN]) {
    assert.ok(stored.every((value) => !value.includes(secret)), `不应持久化 ${secret.slice(0, 3)}...`);
  }
  const tokenHash = await sha256Hex(token);
  const codeHash = await sha256Hex(code);
  assert.ok(stored.includes(tokenHash));
  assert.ok(stored.includes(codeHash));
  assert.ok(!stored.some((value) => value.includes("qm_")));

  // 读取一次以更新 last_used_ms，且错误响应回显里不出现任何密钥明文。
  harness.advance(1234);
  const headRes = await harness.call("GET", "/v1/head", { token });
  await assertError(headRes, 404, "no_head");
  const list = await readJson(await harness.call("GET", "/v1/mobile/tokens", { token: harness.key }));
  assert.equal(list.json.tokens[0].last_used_at_ms, TEST_NOW + 1234);

  const badRes = await harness.call("GET", "/v1/head", { token: `qm_${"Z".repeat(43)}` });
  const bad = await assertError(badRes, 401, "unauthorized");
  assert.ok(!bad.text.includes("qm_"));
  assert.ok(!bad.text.includes(harness.key));
  assert.ok(!bad.text.includes(TEST_SETUP_TOKEN));
});

test("qm_ 只读白名单：GET/HEAD 成功，写/删/变更路由一律 403 forbidden_readonly", async () => {
  const harness = await setupHarness();
  const { commit, head } = await seedRootCommit(harness);
  const libraryId = await libraryIdOf(harness);
  const manifest = buildManifest(libraryId);
  const catalogPut = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest, expected_etag: null },
  });
  assert.equal(catalogPut.status, 200);
  const blobBytes = new TextEncoder().encode("A");
  const blobSha = await sha256Hex(blobBytes);
  const blobPut = await putObject(harness, "o", blobSha, blobBytes);
  assert.equal(blobPut.response.status, 201);

  const { token, token_id: tokenId } = await issueMobileToken(harness);

  // 白名单：health/catalog/head/objects HEAD+GET。
  assert.equal((await harness.call("GET", "/v1/health")).status, 200);
  assert.equal((await harness.call("GET", "/v1/health", { token })).status, 200);
  const catalogGet = await harness.call("GET", "/v1/catalog", { token });
  assert.equal(catalogGet.status, 200);
  assert.deepEqual((await readJson(catalogGet)).json.manifest, manifest);
  const headGet = await harness.call("GET", "/v1/head", { token });
  assert.equal(headGet.status, 200);
  assert.equal((await readJson(headGet)).json.head.commit, commit.sha);
  const headBlob = await harness.call("HEAD", `/v1/objects/o/${blobSha}`, { token });
  assert.equal(headBlob.status, 200);
  assert.equal(headBlob.headers.get("etag"), `"${blobSha}"`);
  const getBlob = await harness.call("GET", `/v1/objects/o/${blobSha}`, { token });
  assert.equal(getBlob.status, 200);
  assert.equal(await getBlob.text(), "A");
  assert.equal((await harness.call("GET", `/v1/objects/m/${commit.sha}`, { token })).status, 200);
  // 白名单内非法对象键仍走只读校验错误，而不是 403。
  await assertError(
    await harness.call("GET", "/v1/objects/x/notsha", { token }),
    400,
    "invalid_object_key",
  );

  // 变更路由全部 403 forbidden_readonly，且不改动状态。
  const newHead = { ...head.value, seq: 2, head_id: "head-2", commit: commit.sha };
  const denied = [
    ["PUT", "/v1/head", { json: { head: newHead, expected_etag: head.value.head_id } }],
    ["POST", "/v1/head", { json: {} }],
    ["DELETE", "/v1/head", {}],
    ["PUT", "/v1/catalog", { json: { manifest, expected_etag: null } }],
    ["POST", "/v1/catalog", { json: {} }],
    ["DELETE", "/v1/catalog", {}],
    ["PUT", `/v1/objects/o/${blobSha}`, { body: blobBytes }],
    ["DELETE", `/v1/objects/o/${blobSha}`, {}],
    ["POST", "/v1/objects/o/" + blobSha, {}],
    ["POST", "/v1/pairing-codes", {}],
    ["POST", "/v1/mobile/pair", { json: { code: "qp_x" } }],
    ["POST", "/v1/setup", { headers: { "x-setup-token": TEST_SETUP_TOKEN } }],
    ["GET", "/v1/mobile/tokens", {}],
    ["DELETE", `/v1/mobile/tokens/${tokenId}`, {}],
    ["GET", "/v1/unknown", {}],
  ];
  for (const [method, path, options] of denied) {
    const response = await harness.call(method, path, { token, ...options });
    const { json, text } = await assertError(response, 403, "forbidden_readonly");
    assert.ok(!text.includes(token), `${method} ${path} 不应回显 token`);
    assert.equal(json.error.code, "forbidden_readonly");
  }

  // 状态未被修改：head 仍为 seed、对象仍在、catalog 未变、未签发新令牌。
  const headAfter = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.equal(headAfter.json.head.head_id, "head-1");
  assert.equal((await harness.call("HEAD", `/v1/objects/o/${blobSha}`, { token: harness.key })).status, 200);
  const listAfter = await readJson(await harness.call("GET", "/v1/mobile/tokens", { token: harness.key }));
  assert.equal(listAfter.json.tokens.length, 1);
  assert.equal(listAfter.json.tokens[0].revoked, false);

  // 未知/非法 qm_ 与缺省/错误 qk_ 为 401 unauthorized。
  for (const [method, path, badToken] of [
    ["GET", "/v1/head", `qm_${"A".repeat(43)}`],
    ["GET", "/v1/head", "qm_short"],
    ["GET", "/v1/head", `qk_${"A".repeat(43)}`],
  ]) {
    await assertError(await harness.call(method, path, { token: badToken }), 401, "unauthorized");
  }
  await assertError(await harness.call("GET", "/v1/head"), 401, "unauthorized");
});

test("qm_ 吊销：立即生效、401 token_revoked 与 unauthorized 可区分、按库绑定", async () => {
  const harness = await setupHarness();
  await seedRootCommit(harness);
  const { token, token_id: tokenId } = await issueMobileToken(harness);

  // 吊销前可读。
  assert.equal((await harness.call("GET", "/v1/head", { token })).status, 200);

  // qm_ 不能自行吊销/列表（默认拒绝）；未知/非法 id 返回 404。
  await assertError(
    await harness.call("DELETE", `/v1/mobile/tokens/${tokenId}`, { token }),
    403,
    "forbidden_readonly",
  );
  await assertError(
    await harness.call("DELETE", "/v1/mobile/tokens/mt_unknown00000000000000", { token: harness.key }),
    404,
    "token_not_found",
  );
  await assertError(
    await harness.call("DELETE", "/v1/mobile/tokens/not-a-token-id", { token: harness.key }),
    404,
    "token_not_found",
  );
  await assertError(
    await harness.call("DELETE", "/v1/mobile/tokens", { token: harness.key }),
    405,
    "method_not_allowed",
  );

  // qk_ 吊销。
  harness.advance(500);
  const revoke = await harness.call("DELETE", `/v1/mobile/tokens/${tokenId}`, {
    token: harness.key,
  });
  const revokeBody = await readJson(revoke);
  assert.equal(revoke.status, 200, revokeBody.text);
  assert.deepEqual(revokeBody.json, {
    ok: true,
    token_id: tokenId,
    revoked: true,
    revoked_at_ms: TEST_NOW + 500,
  });
  assert.ok(!revokeBody.text.includes(token));

  // 重复吊销幂等：保留原 revoked_at_ms。
  harness.advance(100);
  const revokeAgain = await harness.call("DELETE", `/v1/mobile/tokens/${tokenId}`, {
    token: harness.key,
  });
  const revokeAgainBody = await readJson(revokeAgain);
  assert.equal(revokeAgain.status, 200);
  assert.equal(revokeAgainBody.json.revoked_at_ms, TEST_NOW + 500);

  // 列表反映吊销状态。
  const list = await readJson(await harness.call("GET", "/v1/mobile/tokens", { token: harness.key }));
  assert.equal(list.json.tokens[0].revoked, true);
  assert.equal(list.json.tokens[0].revoked_at_ms, TEST_NOW + 500);

  // 吊销后任何请求（含白名单路由与写路由）一律 401 token_revoked，而非 403/404。
  for (const [method, path] of [
    ["GET", "/v1/head"],
    ["GET", "/v1/catalog"],
    ["GET", "/v1/health"],
    ["GET", `/v1/objects/o/${"a".repeat(64)}`],
    ["PUT", "/v1/head"],
    ["PUT", "/v1/catalog"],
    ["GET", "/v1/mobile/tokens"],
  ]) {
    const response = await harness.call(method, path, { token });
    const { text } = await assertError(response, 401, "token_revoked");
    assert.ok(!text.includes(token));
  }
  // 未知 token 仍是 401 unauthorized，错误码可区分。
  await assertError(
    await harness.call("GET", "/v1/head", { token: `qm_${"A".repeat(43)}` }),
    401,
    "unauthorized",
  );

  // 按库绑定：篡改 token 行的 library_id 后认证失败为 unauthorized。
  const { token: token2 } = await issueMobileToken(harness);
  assert.equal((await harness.call("GET", "/v1/head", { token: token2 })).status, 200);
  harness.env.ACCOUNT.entry("main").storage.db
    .prepare("UPDATE mobile_tokens SET library_id = ? WHERE revoked_at_ms IS NULL")
    .run("lib_other_library");
  await assertError(await harness.call("GET", "/v1/head", { token: token2 }), 401, "unauthorized");
});

test("/v1/catalog：qk_ PUT CAS 成功/冲突、qm_ GET 200、qm_ PUT 403、库绑定与规范 JSON", async () => {
  const harness = await setupHarness();
  const libraryId = await libraryIdOf(harness);
  const { token: mobileToken } = await issueMobileToken(harness);

  // 无清单 404（qk_ 与 qm_ 一致）。
  await assertError(await harness.call("GET", "/v1/catalog", { token: harness.key }), 404, "no_catalog");
  await assertError(await harness.call("GET", "/v1/catalog", { token: mobileToken }), 404, "no_catalog");

  const manifest = buildManifest(libraryId);
  const canonical = canonicalCatalogManifestText(manifest);
  const expectedEtag = await sha256Hex(canonical);

  // qk_ 新建（expected_etag=null）。
  const createRes = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest, expected_etag: null },
  });
  const createBody = await readJson(createRes);
  assert.equal(createRes.status, 200, createBody.text);
  assert.deepEqual(createBody.json, { etag: expectedEtag });
  assert.equal(createBody.json.etag, await catalogManifestEtag(manifest));

  // DO 持久化的是规范紧凑 JSON（字段序固定、无空白）。
  const libStorage = harness.env.LIBRARY.entry(libraryId).storage;
  const row = libStorage.rows("SELECT etag, manifest_json FROM catalog WHERE id = 1")[0];
  assert.equal(row.etag, expectedEtag);
  assert.equal(row.manifest_json, canonical);
  assert.equal(row.manifest_json, JSON.stringify(manifest));

  // GET：qk_ 与 qm_ 都返回 manifest + etag。
  const getQk = await readJson(await harness.call("GET", "/v1/catalog", { token: harness.key }));
  assert.deepEqual(getQk.json, { manifest, etag: expectedEtag });
  const getQmRes = await harness.call("GET", "/v1/catalog", { token: mobileToken });
  const getQm = await readJson(getQmRes);
  assert.equal(getQmRes.status, 200);
  assert.deepEqual(getQm.json, { manifest, etag: expectedEtag });

  // 幂等重写：相同 manifest + 当前 etag 成功且 etag 不变。
  const same = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest, expected_etag: expectedEtag },
  });
  assert.equal(same.status, 200);
  assert.equal((await readJson(same)).json.etag, expectedEtag);

  // 冲突：expected_etag=null / 错误 etag / 缺失 expected_etag 均 409 且带 current + etag。
  const nextManifest = buildManifest(libraryId, {
    generated_at_ms: TEST_NOW + 1000,
    item_count: 3,
  });
  for (const json of [
    { manifest: nextManifest, expected_etag: null },
    { manifest: nextManifest, expected_etag: "0".repeat(64) },
    { manifest: nextManifest },
  ]) {
    const conflict = await harness.call("PUT", "/v1/catalog", { token: harness.key, json });
    const { json: body } = await assertError(conflict, 409, "conflict");
    assert.deepEqual(body.current, manifest);
    assert.equal(body.etag, expectedEtag);
  }
  // 冲突后清单未变。
  assert.deepEqual(
    (await readJson(await harness.call("GET", "/v1/catalog", { token: harness.key }))).json.manifest,
    manifest,
  );

  // If-Match 推导 expected etag（支持带引号），更新成功。
  const nextCanonical = canonicalCatalogManifestText(nextManifest);
  const nextEtag = await sha256Hex(nextCanonical);
  const updated = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    headers: { "if-match": `"${expectedEtag}"` },
    json: { manifest: nextManifest },
  });
  const updatedBody = await readJson(updated);
  assert.equal(updated.status, 200, updatedBody.text);
  assert.equal(updatedBody.json.etag, nextEtag);
  assert.equal(updatedBody.json.etag, await catalogManifestEtag(nextManifest));

  // 旧 etag 用 If-Match 更新 -> 409。
  const stale = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    headers: { "if-match": expectedEtag },
    json: { manifest: nextManifest },
  });
  const staleBody = await assertError(stale, 409, "conflict");
  assert.deepEqual(staleBody.json.current, nextManifest);
  assert.equal(staleBody.json.etag, nextEtag);

  // qm_ PUT 403 forbidden_readonly（与 401 吊销区分），清单不变。
  const qmPut = await harness.call("PUT", "/v1/catalog", {
    token: mobileToken,
    json: { manifest, expected_etag: nextEtag },
  });
  await assertError(qmPut, 403, "forbidden_readonly");
  const afterQmPut = await readJson(await harness.call("GET", "/v1/catalog", { token: harness.key }));
  assert.equal(afterQmPut.json.etag, nextEtag);

  // 请求体结构错误 -> 400 invalid_request；缺 manifest -> 422 invalid_catalog。
  for (const json of [{ manifest, expected_etag: null, extra: 1 }, { manifest, expected_etag: 5 }]) {
    await assertError(
      await harness.call("PUT", "/v1/catalog", { token: harness.key, json }),
      400,
      "invalid_request",
    );
  }
  await assertError(
    await harness.call("PUT", "/v1/catalog", { token: harness.key, json: { expected_etag: nextEtag } }),
    422,
    "invalid_catalog",
  );
});

test("/v1/catalog：manifest 严格校验（未知字段/版本/库绑定/分片/计数）", async () => {
  const harness = await setupHarness();
  const libraryId = await libraryIdOf(harness);
  const base = buildManifest(libraryId);
  const invalidCases = [
    ["unknown top-level field", { ...base, extra: 1 }],
    ["unknown shard field", { ...base, shards: [{ sha256: "c".repeat(64), bytes: 100, extra: 1 }] }],
    ["wrong version", { ...base, v: 2 }],
    ["library mismatch", { ...base, library_id: "lib_someone_else" }],
    ["missing library_id", (() => { const m = { ...base }; delete m.library_id; return m; })()],
    ["bad library id", { ...base, library_id: "bad library!" }],
    ["negative item_count", { ...base, item_count: -1 }],
    ["non-int item_count", { ...base, item_count: 1.5 }],
    ["negative generated_at", { ...base, generated_at_ms: -1 }],
    ["shards not array", { ...base, shards: {} }],
    ["empty shards with items", { ...base, item_count: 2, shards: [] }],
    ["shards with zero items", { ...base, item_count: 0, shards: [{ sha256: "c".repeat(64), bytes: 100 }] }],
    ["bad shard sha", { ...base, shards: [{ sha256: "xyz", bytes: 100 }] }],
    ["zero shard bytes", { ...base, shards: [{ sha256: "c".repeat(64), bytes: 0 }] }],
    ["oversize shard bytes", { ...base, shards: [{ sha256: "c".repeat(64), bytes: 33554433 }] }],
    ["duplicate shard sha", {
      ...base,
      shards: [
        { sha256: "c".repeat(64), bytes: 100 },
        { sha256: "c".repeat(64), bytes: 100 },
      ],
    }],
  ];
  for (const [name, manifest] of invalidCases) {
    assert.equal(validateCatalogManifest(manifest, libraryId), false, name);
    const response = await harness.call("PUT", "/v1/catalog", {
      token: harness.key,
      json: { manifest, expected_etag: null },
    });
    await assertError(response, 422, "invalid_catalog");
  }
  // 全部失败后清单仍不存在。
  await assertError(await harness.call("GET", "/v1/catalog", { token: harness.key }), 404, "no_catalog");

  // 空目录（item_count=0, shards=[]）合法。
  const empty = buildManifest(libraryId, { item_count: 0, shards: [] });
  const emptyRes = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest: empty, expected_etag: null },
  });
  assert.equal(emptyRes.status, 200);
  const emptyGet = await readJson(await harness.call("GET", "/v1/catalog", { token: harness.key }));
  assert.deepEqual(emptyGet.json.manifest, empty);
});

test("端到端：桌面传分片 blob + 清单，手机 qm_ 读目录与预览", async () => {
  const harness = await setupHarness();
  const libraryId = await libraryIdOf(harness);
  const shard = {
    v: 1,
    library_id: libraryId,
    items: [
      {
        id: "cap_01j0000000000000000000000a",
        kind: "image",
        title: "透明 PNG 示例",
        folders: ["fld_trip"],
        tags: ["示例"],
        status: "archived",
        deleted: false,
        added_at_ms: TEST_NOW,
        updated_at_ms: TEST_NOW,
        bytes: 2048,
        sha256: "a".repeat(64),
        content_sha256: null,
        preview: { sha256: "b".repeat(64), bytes: 300, w: 512, h: 384, format: "png" },
      },
    ],
  };
  assert.equal(validateCatalogShard(shard, libraryId), true);
  const shardText = canonicalCatalogShardText(shard);
  const shardBytes = new TextEncoder().encode(shardText);
  const shardSha = await sha256Hex(shardBytes);
  const shardPut = await putObject(harness, "o", shardSha, shardBytes);
  assert.equal(shardPut.response.status, 201);

  const manifest = buildManifest(libraryId, {
    item_count: 1,
    shards: [{ sha256: shardSha, bytes: shardBytes.length }],
  });
  const putManifest = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest, expected_etag: null },
  });
  assert.equal(putManifest.status, 200);

  // 手机用 qm_ 走完整发现链路：catalog -> 分片 blob 校验 -> 条目/预览引用。
  const { token } = await issueMobileToken(harness);
  const catalogRes = await harness.call("GET", "/v1/catalog", { token });
  assert.equal(catalogRes.status, 200);
  const catalog = (await readJson(catalogRes)).json;
  assert.equal(catalog.manifest.item_count, 1);
  const shardRef = catalog.manifest.shards[0];
  assert.equal((await harness.call("HEAD", `/v1/objects/o/${shardRef.sha256}`, { token })).status, 200);
  const gotShard = await harness.call("GET", `/v1/objects/o/${shardRef.sha256}`, { token });
  assert.equal(gotShard.status, 200);
  const gotBytes = new Uint8Array(await gotShard.arrayBuffer());
  assert.equal(gotBytes.length, shardRef.bytes);
  assert.equal(await sha256Hex(gotBytes), shardRef.sha256);
  const parsed = JSON.parse(new TextDecoder().decode(gotBytes));
  assert.deepEqual(parsed, shard);
  assert.equal(parsed.items[0].preview.format, "png");
  assert.deepEqual(Object.keys(parsed.items[0].preview), ["sha256", "bytes", "w", "h", "format"]);
});

test("GET /v1/library：qk_/qm_ 只读返回服务端 library_id，与手机配对一致；写/删 403、非 GET 405、吊销 401 且不回显 token", async () => {
  const harness = await setupHarness();
  const libraryId = await libraryIdOf(harness);
  assert.match(libraryId, /^lib_[A-Za-z0-9_-]{22}$/);

  // qk_ 返回服务端 library_id，且不泄露连接密钥。
  const qkRes = await harness.call("GET", "/v1/library", { token: harness.key });
  const qkBody = await readJson(qkRes);
  assert.equal(qkRes.status, 200, qkBody.text);
  assert.deepEqual(qkBody.json, { library_id: libraryId });
  assert.ok(!qkBody.text.includes(harness.key));

  // 与 POST /v1/mobile/pair 返回的 library_id 完全一致。
  const paired = await issueMobileToken(harness);
  assert.equal(paired.library_id, libraryId);
  const token = paired.token;
  const qmRes = await harness.call("GET", "/v1/library", { token });
  const qmBody = await readJson(qmRes);
  assert.equal(qmRes.status, 200, qmBody.text);
  assert.deepEqual(qmBody.json, { library_id: libraryId });
  assert.ok(!qmBody.text.includes(token));

  // qm_ 写/删/其他方法 → 403 forbidden_readonly（未越权）。
  for (const method of ["POST", "PUT", "DELETE"]) {
    const res = await harness.call(method, "/v1/library", { token });
    const err = await assertError(res, 403, "forbidden_readonly");
    assert.ok(!err.text.includes(token));
  }
  // qk_ 非 GET → 405 method_not_allowed；未认证/错误凭据 → 401 unauthorized。
  for (const method of ["POST", "PUT", "DELETE"]) {
    await assertError(
      await harness.call(method, "/v1/library", { token: harness.key }),
      405,
      "method_not_allowed",
    );
  }
  await assertError(await harness.call("GET", "/v1/library"), 401, "unauthorized");
  await assertError(
    await harness.call("GET", "/v1/library", { token: `qk_${"A".repeat(43)}` }),
    401,
    "unauthorized",
  );
  await assertError(
    await harness.call("GET", "/v1/library", { token: `qm_${"A".repeat(43)}` }),
    401,
    "unauthorized",
  );

  // 吊销后任何请求先返回 401 token_revoked，且错误体不回显任何明文凭据。
  const revoke = await harness.call("DELETE", `/v1/mobile/tokens/${paired.token_id}`, {
    token: harness.key,
  });
  assert.equal(revoke.status, 200);
  const revoked = await assertError(
    await harness.call("GET", "/v1/library", { token }),
    401,
    "token_revoked",
  );
  assert.ok(!revoked.text.includes(token));
  assert.ok(!revoked.text.includes(harness.key));
  assert.ok(!revoked.text.includes(TEST_SETUP_TOKEN));
});

test("旧桌面流程回归：setup/pairing/pair/head/objects 语义不变，目录不影响 head", async () => {
  const harness = await setupHarness();

  // setup 幂等与错误不变。
  const setupAgain = await harness.call("POST", "/v1/setup", {
    headers: { "x-setup-token": harness.env.SETUP_TOKEN },
  });
  await assertError(setupAgain, 409, "already_initialized");
  await assertError(
    await harness.call("POST", "/v1/setup", { headers: { "x-setup-token": "wrong-token" } }),
    403,
    "forbidden",
  );

  // pair 正常返回 qk_，且与 setup 一致。
  const code = await issuePairingCode(harness);
  const pairRes = await harness.call("POST", "/v1/pair", { json: { code } });
  assert.equal(pairRes.status, 200);
  assert.equal((await readJson(pairRes)).json.connection_key, harness.key);

  // head 初始 no_head -> seed -> GET -> 冲突/校验错误不变。
  await assertError(await harness.call("GET", "/v1/head", { token: harness.key }), 404, "no_head");
  const seeded = await seedRootCommit(harness);
  const headGet = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.equal(headGet.json.etag, seeded.head.value.head_id);
  assert.deepEqual(headGet.json.head, seeded.head.value);
  const conflict = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: seeded.head.value, expected_etag: null },
  });
  const conflictBody = await assertError(conflict, 409, "conflict");
  assert.deepEqual(conflictBody.json.current, seeded.head.value);

  // objects 上传/读取/删除与配额行为不变。
  const bytes = new TextEncoder().encode("regression-blob");
  const sha = await sha256Hex(bytes);
  const put = await putObject(harness, "o", sha, bytes);
  assert.equal(put.response.status, 201);
  assert.equal(put.json.etag, sha);
  const got = await harness.call("GET", `/v1/objects/o/${sha}`, { token: harness.key });
  assert.equal(got.status, 200);
  assert.equal(await got.text(), "regression-blob");
  const del = await harness.call("DELETE", `/v1/objects/o/${sha}`, { token: harness.key });
  assert.equal(del.status, 200);
  await assertError(
    await harness.call("GET", `/v1/objects/o/${sha}`, { token: harness.key }),
    404,
    "not_found",
  );

  // 写入 catalog（qk_）不影响 head/commit/tree。
  const libraryId = await libraryIdOf(harness);
  const catalogPut = await harness.call("PUT", "/v1/catalog", {
    token: harness.key,
    json: { manifest: buildManifest(libraryId), expected_etag: null },
  });
  assert.equal(catalogPut.status, 200);
  const headAfter = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.deepEqual(headAfter.json.head, seeded.head.value);
  assert.equal(headAfter.json.etag, seeded.head.value.head_id);
  assert.equal(
    (await harness.call("GET", `/v1/objects/m/${seeded.commit.sha}`, { token: harness.key })).status,
    200,
  );
  assert.equal(
    (await harness.call("GET", `/v1/objects/t/${seeded.tree.sha}`, { token: harness.key })).status,
    200,
  );

  // 默认拒绝白名单与正则辅助函数自检。
  assert.equal(isMobileReadonlyAllowed("GET", "/v1/catalog", /^\/v1\/objects\/([^/]+)\/([^/]+)$/), true);
  assert.equal(isMobileReadonlyAllowed("GET", "/v1/library", /^\/v1\/objects\/([^/]+)\/([^/]+)$/), true);
  assert.equal(isMobileReadonlyAllowed("POST", "/v1/library", /^\/v1\/objects\/([^/]+)\/([^/]+)$/), false);
  assert.equal(isMobileReadonlyAllowed("PUT", "/v1/catalog", /^\/v1\/objects\/([^/]+)\/([^/]+)$/), false);
  assert.equal(isMobileReadonlyAllowed("GET", "/v1/mobile/tokens", /^\/v1\/objects\/([^/]+)\/([^/]+)$/), false);
});
