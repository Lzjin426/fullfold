import test from "node:test";
import assert from "node:assert/strict";
import {
  createHarness,
  setupHarness,
  readJson,
  makeTree,
  makeCommit,
  makeHead,
  putObject,
  rawPutObject,
  seedRootCommit,
  TEST_NOW,
  TEST_SETUP_TOKEN,
} from "./helpers.js";
import { sha256Hex } from "../src/auth.js";

test("health 无鉴权并报告存储模式", async () => {
  for (const [mode, expected] of [["do", "do"], ["r2", "r2"]]) {
    const harness = createHarness({ mode });
    const response = await harness.call("GET", "/v1/health");
    const { text, json } = await readJson(response);
    assert.equal(response.status, 200);
    assert.equal(text, JSON.stringify(json));
    assert.deepEqual(json, {
      ok: true,
      service: "fullfold-cloud-sync",
      protocol: "fullfold-sync/1",
      storage: expected,
    });
  }
});

test("setup 校验 SETUP_TOKEN、仅首次成功且只持久化哈希", async () => {
  const disabled = createHarness({ setupToken: null });
  const disabledRes = await disabled.call("POST", "/v1/setup", {
    headers: { "x-setup-token": TEST_SETUP_TOKEN },
  });
  assert.equal(disabledRes.status, 503);
  assert.equal((await readJson(disabledRes)).json.error.code, "setup_disabled");

  const harness = createHarness();
  for (const headers of [{}, { "x-setup-token": "wrong-token" }]) {
    const response = await harness.call("POST", "/v1/setup", { headers });
    const { text, json } = await readJson(response);
    assert.equal(response.status, 403);
    assert.equal(json.error.code, "forbidden");
    assert.ok(!text.includes(TEST_SETUP_TOKEN));
  }

  const first = await harness.setup();
  assert.equal(first.response.status, 200);
  assert.match(first.key, /^qk_[A-Za-z0-9_-]{43}$/);
  assert.deepEqual(Object.keys(first.data), ["connection_key"]);
  assert.equal(first.text, JSON.stringify(first.data));

  const stored = harness.storedStrings();
  assert.ok(stored.every((value) => !value.includes(first.key)));
  assert.ok(stored.every((value) => !value.includes("qk_")));
  assert.ok(stored.includes(await sha256Hex(first.key)));
  const accountRows = harness.env.ACCOUNT.entry("main").storage.rows(
    "SELECT account_id, library_id, qk_sha256 FROM account",
  );
  assert.equal(accountRows.length, 1);
  assert.equal(accountRows[0].qk_sha256, await sha256Hex(first.key));
  assert.ok(!("qk_plaintext" in accountRows[0]));

  const libraries = harness.env.DB.rows("SELECT library_id, account_id FROM libraries");
  assert.equal(libraries.length, 1);
  assert.equal(libraries[0].account_id, accountRows[0].account_id);
  assert.equal(libraries[0].library_id, accountRows[0].library_id);

  const second = await harness.call("POST", "/v1/setup", {
    headers: { "x-setup-token": TEST_SETUP_TOKEN },
  });
  assert.equal(second.status, 409);
  assert.equal((await readJson(second)).json.error.code, "already_initialized");
});

test("并发 setup 只允许一个成功", async () => {
  const harness = createHarness();
  const call = () => harness.call("POST", "/v1/setup", {
    headers: { "x-setup-token": TEST_SETUP_TOKEN },
  });
  const responses = await Promise.all([call(), call(), call()]);
  const statuses = responses.map((response) => response.status).sort();
  assert.deepEqual(statuses, [200, 409, 409]);
  assert.equal(harness.env.DB.rows("SELECT library_id FROM libraries").length, 1);
});

test("鉴权缺失/错误/非 Bearer 一律固定 401 且不回显密钥", async () => {
  const harness = await setupHarness();
  const badKey = "qk_this-is-a-wrong-key-but-must-not-leak";
  const cases = [
    { path: "/v1/head", headers: {} },
    { path: "/v1/head", headers: { authorization: `Bearer ${badKey}` } },
    { path: "/v1/head", headers: { authorization: `Basic ${btoa("alice:secret")}` } },
    { path: "/v1/head", headers: { authorization: "Bearer" } },
    { path: "/v1/head", headers: { authorization: `Bearer ${harness.key}x` } },
  ];
  for (const item of cases) {
    const response = await harness.call("GET", item.path, { headers: item.headers });
    const { text, json } = await readJson(response);
    assert.equal(response.status, 401);
    assert.deepEqual(json, { error: { code: "unauthorized", message: "unauthorized" } });
    assert.ok(!text.includes(badKey));
    assert.ok(!text.includes(harness.key));
  }
  const ok = await harness.call("GET", "/v1/head", { token: harness.key });
  assert.equal(ok.status, 404);
  assert.equal((await readJson(ok)).json.error.code, "no_head");
});

test("配对码 TTL 10 分钟、一次性消费且存储只存哈希", async () => {
  const harness = await setupHarness();
  const created = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
  const { json: createdJson } = await readJson(created);
  assert.equal(created.status, 201);
  assert.match(createdJson.code, /^qp_[A-Za-z0-9_-]+$/);
  assert.equal(createdJson.expires_at_ms - harness.now(), 600000);
  assert.deepEqual(Object.keys(createdJson).sort(), ["code", "expires_at_ms"]);

  const stored = harness.storedStrings();
  assert.ok(stored.every((value) => !value.includes(createdJson.code)));
  assert.ok(stored.every((value) => !value.includes("qp_")));
  assert.ok(stored.every((value) => !value.includes(harness.key)));
  assert.ok(stored.includes(await sha256Hex(createdJson.code)));

  const paired = await harness.call("POST", "/v1/pair", { json: { code: createdJson.code } });
  const { text: pairText, json: pairJson } = await readJson(paired);
  assert.equal(paired.status, 200);
  assert.equal(pairJson.connection_key, harness.key);
  assert.deepEqual(Object.keys(pairJson), ["connection_key"]);

  const replay = await harness.call("POST", "/v1/pair", { json: { code: createdJson.code } });
  const { text: replayText, json: replayJson } = await readJson(replay);
  assert.equal(replay.status, 401);
  assert.equal(replayJson.error.code, "pair_invalid");
  assert.ok(!replayText.includes(createdJson.code));
  assert.ok(!pairText.includes("qp_"));

  const unknown = await harness.call("POST", "/v1/pair", {
    json: { code: `qp_${"A".repeat(32)}` },
  });
  assert.equal(unknown.status, 401);
  assert.equal((await readJson(unknown)).json.error.code, "pair_invalid");
  const malformed = await harness.call("POST", "/v1/pair", { json: { code: "not-a-code" } });
  assert.equal(malformed.status, 401);
  assert.equal((await readJson(malformed)).json.error.code, "pair_invalid");
});

test("并发消费同一配对码仅一个成功", async () => {
  const harness = await setupHarness();
  const created = await readJson(
    await harness.call("POST", "/v1/pairing-codes", { token: harness.key }),
  );
  const code = created.json.code;
  const results = await Promise.all([
    harness.call("POST", "/v1/pair", { json: { code } }),
    harness.call("POST", "/v1/pair", { json: { code } }),
    harness.call("POST", "/v1/pair", { json: { code } }),
  ]);
  const parsed = await Promise.all(results.map((response) => readJson(response)));
  const successes = parsed.filter((it, index) => results[index].status === 200);
  const failures = parsed.filter((it, index) => results[index].status === 401);
  assert.equal(successes.length, 1);
  assert.equal(failures.length, 2);
  assert.equal(successes[0].json.connection_key, harness.key);
  for (const failure of failures) assert.equal(failure.json.error.code, "pair_invalid");
});

test("配对码过期拒绝 pair_expired 且不因重放误判", async () => {
  const harness = await setupHarness();
  const created = await readJson(
    await harness.call("POST", "/v1/pairing-codes", { token: harness.key }),
  );
  harness.advance(599999);
  const stillValid = await harness.call("POST", "/v1/pair", { json: { code: created.json.code } });
  assert.equal(stillValid.status, 200);

  const second = await readJson(
    await harness.call("POST", "/v1/pairing-codes", { token: harness.key }),
  );
  harness.advance(600000);
  const expired = await harness.call("POST", "/v1/pair", { json: { code: second.json.code } });
  const expiredBody = await readJson(expired);
  assert.equal(expired.status, 401);
  assert.equal(expiredBody.json.error.code, "pair_expired");
  assert.ok(!expiredBody.text.includes(second.json.code));
});

test("每个账号最多 8 个未使用配对码，过期自动清理", async () => {
  const harness = await setupHarness();
  const codes = [];
  for (let i = 0; i < 8; i += 1) {
    const response = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
    assert.equal(response.status, 201);
    codes.push((await readJson(response)).json.code);
  }
  const ninth = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
  const ninthBody = await readJson(ninth);
  assert.equal(ninth.status, 429);
  assert.equal(ninthBody.json.error.code, "too_many_pairing_codes");
  assert.ok(ninthBody.json.error.retry_after_ms > 0);
  assert.ok(Number(ninth.headers.get("retry-after")) >= 1);

  const consumed = await harness.call("POST", "/v1/pair", { json: { code: codes[0] } });
  assert.equal(consumed.status, 200);
  const replacement = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
  assert.equal(replacement.status, 201);

  harness.advance(600000);
  const afterExpiry = await harness.call("POST", "/v1/pairing-codes", { token: harness.key });
  assert.equal(afterExpiry.status, 201);
});

test("SETUP_TOKEN 变更后配对返回 pair_unavailable 且不消耗配对码", async () => {
  const harness = await setupHarness();
  const created = await readJson(
    await harness.call("POST", "/v1/pairing-codes", { token: harness.key }),
  );
  const original = harness.env.SETUP_TOKEN;
  harness.env.SETUP_TOKEN = "rotated-setup-token-0123456789abcdef0123456789abcdef";
  const unavailable = await harness.call("POST", "/v1/pair", { json: { code: created.json.code } });
  assert.equal(unavailable.status, 503);
  assert.equal((await readJson(unavailable)).json.error.code, "pair_unavailable");
  harness.env.SETUP_TOKEN = original;
  const retried = await harness.call("POST", "/v1/pair", { json: { code: created.json.code } });
  assert.equal(retried.status, 200);
});

test("无 head 时缺少 expected_etag 或 seq 非 1 返回 409", async () => {
  const harness = await setupHarness();
  const tree = await makeTree([]);
  await putObject(harness, "t", tree.sha, tree.bytes);
  const commit = await makeCommit({ seq: 1, tree: tree.sha, parents: [] });
  await putObject(harness, "m", commit.sha, commit.bytes);
  const head = makeHead({ seq: 1, commit: commit.sha, headId: "head-1" });
  const missing = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: head.value },
  });
  const missingBody = await readJson(missing);
  assert.equal(missing.status, 409);
  assert.equal(missingBody.json.error.code, "conflict");
  assert.equal(missingBody.json.current, null);
  const wrongSeq = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: { ...head.value, seq: 2 }, expected_etag: null },
  });
  assert.equal(wrongSeq.status, 409);
  assert.equal((await readJson(wrongSeq)).json.current, null);
});

test("head CAS 创建、冲突、seq 递增、parent 与对象校验", async () => {
  const harness = await setupHarness();
  const emptyHead = await harness.call("GET", "/v1/head", { token: harness.key });
  assert.equal(emptyHead.status, 404);
  assert.equal((await readJson(emptyHead)).json.error.code, "no_head");

  const root = await seedRootCommit(harness);
  assert.equal(root.response.status, 200);
  assert.deepEqual(root.result.json, { etag: "head-1" });
  const fetched = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.deepEqual(fetched.json, { head: root.head.value, etag: "head-1" });

  const libRow = harness.env.DB.rows("SELECT * FROM libraries")[0];
  assert.equal(libRow.head_id, "head-1");
  assert.equal(Number(libRow.head_seq), 1);
  assert.equal(libRow.head_commit, root.commit.sha);
  assert.equal(harness.env.DB.rows("SELECT * FROM commit_history").length, 1);

  const tree2 = await makeTree([{ path: "b.txt", sha: await sha256Hex("B"), size: 1, chunked: false }]);
  await putObject(harness, "t", tree2.sha, tree2.bytes);
  const commit2 = await makeCommit({ seq: 2, tree: tree2.sha, parents: [root.commit.sha] });
  await putObject(harness, "m", commit2.sha, commit2.bytes);
  const head2 = makeHead({ seq: 2, commit: commit2.sha, headId: "head-2" });

  const missingExpected = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: head2.value },
  });
  const missingBody = await readJson(missingExpected);
  assert.equal(missingExpected.status, 409);
  assert.equal(missingBody.json.error.code, "conflict");
  assert.deepEqual(missingBody.json.current, root.head.value);

  const wrongExpected = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: head2.value, expected_etag: "head-other" },
  });
  assert.equal(wrongExpected.status, 409);
  assert.deepEqual((await readJson(wrongExpected)).json.current, root.head.value);

  const tree3 = await makeTree([]);
  await putObject(harness, "t", tree3.sha, tree3.bytes);
  const commit3 = await makeCommit({ seq: 3, tree: tree3.sha, parents: [root.commit.sha] });
  await putObject(harness, "m", commit3.sha, commit3.bytes);
  const head3 = makeHead({ seq: 3, commit: commit3.sha, headId: "head-3" });
  const badSeq = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: head3.value, expected_etag: "head-1" },
  });
  assert.equal(badSeq.status, 409);
  assert.deepEqual((await readJson(badSeq)).json.current, root.head.value);

  const orphanCommit = await makeCommit({ seq: 2, tree: tree2.sha, parents: [] });
  await putObject(harness, "m", orphanCommit.sha, orphanCommit.bytes);
  const orphanHead = makeHead({ seq: 2, commit: orphanCommit.sha, headId: "head-orphan" });
  const invalidParent = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: orphanHead.value, expected_etag: "head-1" },
  });
  assert.equal(invalidParent.status, 409);
  assert.equal((await readJson(invalidParent)).json.error.code, "invalid_parent");

  const missingCommit = makeHead({
    seq: 2,
    commit: await sha256Hex("missing commit"),
    headId: "head-missing-commit",
  });
  const missingCommitRes = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: missingCommit.value, expected_etag: "head-1" },
  });
  assert.equal(missingCommitRes.status, 422);
  assert.equal((await readJson(missingCommitRes)).json.error.code, "invalid_head");

  const missingTreeSha = await sha256Hex("missing tree");
  const missingTreeCommit = await makeCommit({
    seq: 2,
    tree: missingTreeSha,
    parents: [root.commit.sha],
  });
  await putObject(harness, "m", missingTreeCommit.sha, missingTreeCommit.bytes);
  const missingTreeHead = makeHead({
    seq: 2,
    commit: missingTreeCommit.sha,
    headId: "head-missing-tree",
  });
  const missingTreeRes = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: missingTreeHead.value, expected_etag: "head-1" },
  });
  assert.equal(missingTreeRes.status, 422);
  assert.equal((await readJson(missingTreeRes)).json.error.code, "invalid_head");

  const nonCanonicalTreeBytes = new TextEncoder().encode('{"v":1, "entries":[]}');
  const nonCanonicalTreeSha = await sha256Hex(nonCanonicalTreeBytes);
  await rawPutObject(harness, "t", nonCanonicalTreeSha, nonCanonicalTreeBytes);
  const badTreeCommit = await makeCommit({
    seq: 2,
    tree: nonCanonicalTreeSha,
    parents: [root.commit.sha],
  });
  await putObject(harness, "m", badTreeCommit.sha, badTreeCommit.bytes);
  const badTreeHead = makeHead({ seq: 2, commit: badTreeCommit.sha, headId: "head-bad-tree" });
  const badTreeRes = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: badTreeHead.value, expected_etag: "head-1" },
  });
  assert.equal(badTreeRes.status, 422);

  const invalidHeads = [
    { ...head2.value, v: 2 },
    { ...head2.value, commit: "not-sha" },
    { ...head2.value, device: "   " },
    { ...head2.value, head_id: "" },
    { ...head2.value, seq: 0 },
  ];
  for (const invalidHead of invalidHeads) {
    const response = await harness.call("PUT", "/v1/head", {
      token: harness.key,
      json: { head: invalidHead, expected_etag: "head-1" },
    });
    assert.equal(response.status, 422);
    assert.equal((await readJson(response)).json.error.code, "invalid_head");
  }

  const commitSeqMismatch = await makeCommit({
    seq: 1,
    tree: tree2.sha,
    parents: [root.commit.sha],
  });
  await putObject(harness, "m", commitSeqMismatch.sha, commitSeqMismatch.bytes);
  const seqMismatchHead = makeHead({
    seq: 2,
    commit: commitSeqMismatch.sha,
    headId: "head-seq-mismatch",
  });
  const seqMismatchRes = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    json: { head: seqMismatchHead.value, expected_etag: "head-1" },
  });
  assert.equal(seqMismatchRes.status, 422);

  // If-Match 优先于 body expected_etag，且支持带引号的 ETag。
  const updated = await harness.call("PUT", "/v1/head", {
    token: harness.key,
    headers: { "if-match": '"head-1"' },
    json: { head: head2.value, expected_etag: null },
  });
  assert.equal(updated.status, 200);
  assert.deepEqual((await readJson(updated)).json, { etag: "head-2" });
  const finalHead = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.deepEqual(finalHead.json, { head: head2.value, etag: "head-2" });
  const history = harness.env.DB.rows("SELECT seq, head_id, commit_sha FROM commit_history ORDER BY seq");
  assert.equal(history.length, 2);
  assert.equal(history[1].head_id, "head-2");
  assert.equal(Number(history[1].seq), 2);
});

test("并发 PUT head 仅一个成功且 head 不损坏", async () => {
  const harness = await setupHarness();
  const root = await seedRootCommit(harness);
  const treeA = await makeTree([{ path: "a.txt", sha: await sha256Hex("A2"), size: 2, chunked: false }]);
  const treeB = await makeTree([{ path: "b.txt", sha: await sha256Hex("B2"), size: 2, chunked: false }]);
  await putObject(harness, "t", treeA.sha, treeA.bytes);
  await putObject(harness, "t", treeB.sha, treeB.bytes);
  const commitA = await makeCommit({
    seq: 2,
    tree: treeA.sha,
    parents: [root.commit.sha],
    message: "device A",
  });
  const commitB = await makeCommit({
    seq: 2,
    tree: treeB.sha,
    parents: [root.commit.sha],
    message: "device B",
  });
  await putObject(harness, "m", commitA.sha, commitA.bytes);
  await putObject(harness, "m", commitB.sha, commitB.bytes);
  const headA = makeHead({ seq: 2, commit: commitA.sha, headId: "head-A" });
  const headB = makeHead({ seq: 2, commit: commitB.sha, headId: "head-B" });
  const [resA, resB] = await Promise.all([
    harness.call("PUT", "/v1/head", {
      token: harness.key,
      json: { head: headA.value, expected_etag: "head-1" },
    }),
    harness.call("PUT", "/v1/head", {
      token: harness.key,
      json: { head: headB.value, expected_etag: "head-1" },
    }),
  ]);
  const parsedA = await readJson(resA);
  const parsedB = await readJson(resB);
  const statuses = [resA.status, resB.status].sort((a, b) => a - b);
  assert.deepEqual(statuses, [200, 409]);
  const winner = resA.status === 200 ? parsedA.json.etag : parsedB.json.etag;
  const loser = resA.status === 409 ? parsedA.json : parsedB.json;
  assert.ok(winner === "head-A" || winner === "head-B");
  assert.equal(loser.error.code, "conflict");
  assert.equal(loser.current.seq, 2);
  assert.equal(loser.current.head_id, winner);
  const fetched = await readJson(await harness.call("GET", "/v1/head", { token: harness.key }));
  assert.equal(fetched.json.etag, winner);
  assert.equal(fetched.json.head.seq, 2);
});

test("未知路由 404、错误方法 405 与紧凑 JSON 错误体", async () => {
  const harness = await setupHarness();
  const unknown = await harness.call("GET", "/v1/unknown");
  assert.equal(unknown.status, 404);
  assert.equal((await readJson(unknown)).json.error.code, "not_found");
  const wrongMethod = await harness.call("GET", "/v1/setup");
  assert.equal(wrongMethod.status, 405);
  assert.equal((await readJson(wrongMethod)).json.error.code, "method_not_allowed");
  const pairBad = await harness.call("POST", "/v1/pair", { body: "{" });
  assert.equal(pairBad.status, 400);
  assert.equal((await readJson(pairBad)).json.error.code, "invalid_request");
});
