import test from "node:test";
import assert from "node:assert/strict";
import {
  accountIdOf,
  createHarness,
  readJson,
  putObject,
  setupHarness,
  TEST_NOW,
} from "./helpers.js";
import { sha256Hex } from "../src/auth.js";
import {
  canonicalCommitText,
  canonicalFileIndexText,
  canonicalTreeText,
} from "../src/objects.js";

const MiB = 1024 * 1024;
const CHUNK = 8 * MiB;
const THRESHOLD = 32 * MiB;

function encode(text) {
  return new TextEncoder().encode(text);
}

function makeIndex(fileSha, size, chunks) {
  const value = { v: 1, kind: "chunked", sha256: fileSha, size, chunk_size: CHUNK, chunks };
  const text = canonicalFileIndexText(value);
  return { value, text, bytes: encode(text) };
}

function rawBytes(text) {
  return encode(text);
}

async function runObjectStoreSuite(mode) {
  const harness = await setupHarness({ mode });
  const accountId = accountIdOf(harness);

  const blobBytes = encode("hello fullfold sync");
  const blobSha = await sha256Hex(blobBytes);
  const first = await putObject(harness, "o", blobSha, blobBytes);
  assert.equal(first.response.status, 201);
  assert.deepEqual(first.json, { ok: true, etag: blobSha });
  assert.equal(first.text, JSON.stringify(first.json));

  const second = await putObject(harness, "o", blobSha, blobBytes);
  assert.equal(second.response.status, 200);
  const objectRows = harness.env.ACCOUNT.entry("main").storage.rows(
    "SELECT object_key, size_bytes FROM objects",
  );
  assert.equal(objectRows.length, 1);
  assert.equal(Number(objectRows[0].size_bytes), blobBytes.length);

  const head = await harness.call("HEAD", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(head.status, 200);
  assert.equal(head.headers.get("content-length"), String(blobBytes.length));
  assert.equal(head.headers.get("etag"), `"${blobSha}"`);

  const got = await harness.call("GET", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(got.status, 200);
  assert.equal(got.headers.get("content-type"), "application/octet-stream");
  assert.equal(got.headers.get("etag"), `"${blobSha}"`);
  assert.deepEqual(new Uint8Array(await got.arrayBuffer()), blobBytes);

  if (mode === "r2") {
    assert.equal(accountIdOf(harness), accountId);
    const keys = [...harness.env.R2_BUCKET.objects.keys()];
    assert.ok(keys.every((key) => key.startsWith(`accounts/${accountId}/objects/`)));
    assert.ok(keys.includes(`accounts/${accountId}/objects/o/${blobSha}`));
    assert.equal(harness.env.BLOBS.allStorages().length, 0);
  } else {
    const entries = harness.env.BLOBS.allStorages();
    assert.equal(entries.length, 1);
    const blobsRows = entries[0].storage.rows("SELECT object_key, size_bytes FROM blob_objects");
    assert.equal(blobsRows.length, 1);
    assert.equal(blobsRows[0].object_key, `o/${blobSha}`);
  }

  // 零字节 blob（空文件）也必须可存取且计 0 字节。
  const empty = new Uint8Array(0);
  const emptySha = await sha256Hex(empty);
  const emptyPut = await putObject(harness, "o", emptySha, empty);
  assert.equal(emptyPut.response.status, 201);
  const emptyGet = await harness.call("GET", `/v1/objects/o/${emptySha}`, { token: harness.key });
  assert.equal(emptyGet.status, 200);
  assert.equal((await emptyGet.arrayBuffer()).byteLength, 0);
  const emptyHead = await harness.call("HEAD", `/v1/objects/o/${emptySha}`, { token: harness.key });
  assert.equal(emptyHead.headers.get("content-length"), "0");
  await harness.call("DELETE", `/v1/objects/o/${emptySha}`, { token: harness.key });

  const chunkBytes = encode("chunk payload");
  const chunkSha = await sha256Hex(chunkBytes);
  const chunkPut = await putObject(harness, "c", chunkSha, chunkBytes);
  assert.equal(chunkPut.response.status, 201);
  const badChunk = await putObject(harness, "c", await sha256Hex("other"), chunkBytes);
  assert.equal(badChunk.response.status, 422);
  assert.equal(badChunk.json.error.code, "invalid_object");
  const emptyChunk = await putObject(harness, "c", await sha256Hex(new Uint8Array(0)), new Uint8Array(0));
  assert.equal(emptyChunk.response.status, 422);

  const badBlob = await putObject(harness, "o", await sha256Hex("different"), blobBytes);
  assert.equal(badBlob.response.status, 422);
  assert.equal(badBlob.json.error.code, "invalid_object");

  const del = await harness.call("DELETE", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(del.status, 200);
  assert.deepEqual((await readJson(del)).json, { ok: true });
  assert.equal(harness.env.ACCOUNT.entry("main").storage.rows("SELECT * FROM objects WHERE object_key = ?", `o/${blobSha}`).length, 0);
  const gone = await harness.call("GET", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(gone.status, 404);
  assert.equal((await readJson(gone)).json.error.code, "not_found");
  const goneHead = await harness.call("HEAD", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(goneHead.status, 404);
  const delAgain = await harness.call("DELETE", `/v1/objects/o/${blobSha}`, { token: harness.key });
  assert.equal(delAgain.status, 200);
}

for (const mode of ["do", "r2"]) {
  test(`对象存取、幂等与删除（${mode} 模式）`, async () => {
    await runObjectStoreSuite(mode);
  });
}

test("DO 模式多分片对象读写一致", async () => {
  const harness = await setupHarness({ mode: "do" });
  const bytes = new Uint8Array(1_200_000);
  for (let i = 0; i < bytes.length; i += 1) bytes[i] = i % 251;
  const sha = await sha256Hex(bytes);
  const put = await putObject(harness, "o", sha, bytes);
  assert.equal(put.response.status, 201);
  const blobs = harness.env.BLOBS.allStorages()[0].storage;
  assert.equal(Number(blobs.rows("SELECT part_count FROM blob_objects")[0].part_count), 3);
  const got = await harness.call("GET", `/v1/objects/o/${sha}`, { token: harness.key });
  assert.equal(got.status, 200);
  assert.deepEqual(new Uint8Array(await got.arrayBuffer()), bytes);
  const head = await harness.call("HEAD", `/v1/objects/o/${sha}`, { token: harness.key });
  assert.equal(head.headers.get("content-length"), String(bytes.length));
});

test("非法 kind / sha 路径返回 400，未授权优先 401", async () => {
  const harness = await setupHarness();
  const sha = await sha256Hex("x");
  for (const path of [
    `/v1/objects/x/${sha}`,
    `/v1/objects/o/abc`,
    `/v1/objects/o/${"A".repeat(64)}`,
    `/v1/objects/oo/${sha}`,
  ]) {
    const response = await harness.call("GET", path, { token: harness.key });
    assert.equal(response.status, 400);
    assert.equal((await readJson(response)).json.error.code, "invalid_object_key");
  }
  const unauth = await harness.call("PUT", `/v1/objects/o/${sha}`, { body: encode("x") });
  assert.equal(unauth.status, 401);
});

test("Tree 对象信封正反例", async () => {
  const harness = await setupHarness();
  const shaA = await sha256Hex("tree-a");
  const shaB = await sha256Hex("tree-b");
  const validTree = {
    v: 1,
    entries: [
      { path: "A.txt", sha: shaA, size: THRESHOLD, chunked: false },
      { path: "b/二.txt", sha: shaB, size: THRESHOLD + 1, chunked: true },
    ],
  };
  const validText = canonicalTreeText(validTree);
  const validBytes = encode(validText);
  const validSha = await sha256Hex(validBytes);
  const ok = await putObject(harness, "t", validSha, validBytes);
  assert.equal(ok.response.status, 201);

  const invalidCases = [
    encode(JSON.stringify({ v: 1, entries: [validTree.entries[1], validTree.entries[0]] })),
    encode(JSON.stringify({ v: 1, entries: [validTree.entries[0], validTree.entries[0]] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], chunked: true }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[1], chunked: false }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], path: "/abs" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], path: "a/../b" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], path: "C:/x" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], path: "a\\b" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], path: "a//b" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], sha: "bad" }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], size: -1 }] })),
    encode(JSON.stringify({ v: 1, entries: [{ ...validTree.entries[0], extra: true }] })),
    encode(JSON.stringify({ v: 2, entries: [] })),
    encode(JSON.stringify({ v: 1, entries: [], extra: 1 })),
    encode(JSON.stringify({ v: 1, entries: [] }, null, 2)),
  ];
  for (const bytes of invalidCases) {
    const response = await putObject(harness, "t", await sha256Hex(bytes), bytes);
    assert.equal(response.response.status, 422);
    assert.equal(response.json.error.code, "invalid_object");
  }
  const mismatchedKey = await putObject(harness, "t", await sha256Hex("wrong"), validBytes);
  assert.equal(mismatchedKey.response.status, 422);
});

test("Tree 路径严格按 UTF-8 字节序排序（非 UTF-16 顺序）", async () => {
  const harness = await setupHarness();
  const sha = await sha256Hex("utf8-sort");
  const bmp = { path: ".txt", sha, size: 1, chunked: false };
  const supplementary = { path: "\u{10000}.txt", sha, size: 1, chunked: false };
  // U+E000 的 UTF-8 首字节 0xEE 小于 U+10000 的 0xF0；UTF-16 比较会得到相反顺序。
  const sorted = encode(JSON.stringify({ v: 1, entries: [bmp, supplementary] }));
  const ok = await putObject(harness, "t", await sha256Hex(sorted), sorted);
  assert.equal(ok.response.status, 201);
  const reversed = encode(JSON.stringify({ v: 1, entries: [supplementary, bmp] }));
  const bad = await putObject(harness, "t", await sha256Hex(reversed), reversed);
  assert.equal(bad.response.status, 422);
});

test("Commit 对象信封正反例", async () => {
  const harness = await setupHarness();
  const treeSha = await sha256Hex("tree");
  const parentSha = await sha256Hex("parent");
  const valid = {
    v: 1,
    seq: 2,
    tree: treeSha,
    parents: [parentSha],
    device: "alice-device",
    device_name: "Alice 的电脑",
    time_ms: TEST_NOW,
    message: "同步",
    enc: "none",
    app: "fullfold/0.1.10",
    format: 1,
  };
  const text = canonicalCommitText(valid);
  const bytes = encode(text);
  const sha = await sha256Hex(bytes);
  const ok = await putObject(harness, "m", sha, bytes);
  assert.equal(ok.response.status, 201);

  const badObjects = [
    { ...valid, v: 2 },
    { ...valid, format: 2 },
    { ...valid, enc: "aes" },
    { ...valid, seq: 0 },
    { ...valid, seq: 1.5 },
    { ...valid, tree: "bad" },
    { ...valid, parents: ["bad"] },
    { ...valid, device: " " },
    { ...valid, app: " " },
    { ...valid, device_name: 5 },
    { ...valid, extra: 1 },
  ];
  for (const bad of badObjects) {
    const badBytes = encode(JSON.stringify(bad));
    const response = await putObject(harness, "m", await sha256Hex(badBytes), badBytes);
    assert.equal(response.response.status, 422, JSON.stringify(bad));
    assert.equal(response.json.error.code, "invalid_object");
  }
  const nonCanonical = encode(JSON.stringify(valid, null, 2));
  const nc = await putObject(harness, "m", await sha256Hex(nonCanonical), nonCanonical);
  assert.equal(nc.response.status, 422);
  const keyMismatch = await putObject(harness, "m", await sha256Hex("wrong"), bytes);
  assert.equal(keyMismatch.response.status, 422);
});

test("FileIndex 对象信封与分块约束正反例", async () => {
  const harness = await setupHarness();
  const fileSha = await sha256Hex("large-file-content");
  const chunkHashes = await Promise.all([0, 1, 2, 3, 4].map((i) => sha256Hex(`chunk-${i}`)));
  const chunks = [
    { sha: chunkHashes[0], size: CHUNK },
    { sha: chunkHashes[1], size: CHUNK },
    { sha: chunkHashes[2], size: CHUNK },
    { sha: chunkHashes[3], size: CHUNK },
    { sha: chunkHashes[4], size: 10 },
  ];
  const valid = makeIndex(fileSha, THRESHOLD + 10, chunks);
  const ok = await putObject(harness, "i", fileSha, valid.bytes);
  assert.equal(ok.response.status, 201);
  // FileIndex 键是整文件 sha，不等于清单 JSON 自身的哈希。
  assert.notEqual(fileSha, await sha256Hex(valid.bytes));
  const got = await harness.call("GET", `/v1/objects/i/${fileSha}`, { token: harness.key });
  assert.deepEqual(new Uint8Array(await got.arrayBuffer()), valid.bytes);

  const nonFinalShort = makeIndex(fileSha, THRESHOLD + 11, [
    { sha: chunkHashes[0], size: CHUNK - 1 },
    { sha: chunkHashes[1], size: CHUNK },
    { sha: chunkHashes[2], size: CHUNK },
    { sha: chunkHashes[3], size: CHUNK },
    { sha: chunkHashes[4], size: 12 },
  ]);
  const totalMismatch = makeIndex(fileSha, THRESHOLD + 11, chunks);
  const zeroTail = makeIndex(fileSha, THRESHOLD + 10, [
    { sha: chunkHashes[0], size: CHUNK },
    { sha: chunkHashes[1], size: CHUNK },
    { sha: chunkHashes[2], size: CHUNK },
    { sha: chunkHashes[3], size: CHUNK },
    { sha: chunkHashes[4], size: 0 },
  ]);
  const wrongChunkSize = makeIndex(
    fileSha,
    THRESHOLD + 10,
    chunks.map((chunk) => ({
      ...chunk,
      size: chunk.size === CHUNK ? CHUNK / 2 : chunk.size,
    })),
  );
  const tooMany = [];
  const totalChunks = 129;
  const bigSize = 1024 * MiB + 1;
  for (let i = 0; i < totalChunks; i += 1) {
    tooMany.push({ sha: chunkHashes[i % chunkHashes.length], size: i === totalChunks - 1 ? 1 : CHUNK });
  }
  const overMax = makeIndex(fileSha, bigSize, tooMany);
  const extraField = { ...valid.value, extra: true };
  const extraBytes = encode(JSON.stringify(extraField));
  const badShaBytes = encode(canonicalFileIndexText({ ...valid.value, sha256: "not-a-sha" }));
  const candidates = [
    { key: fileSha, bytes: nonFinalShort.bytes },
    { key: fileSha, bytes: totalMismatch.bytes },
    { key: fileSha, bytes: zeroTail.bytes },
    { key: fileSha, bytes: wrongChunkSize.bytes },
    { key: fileSha, bytes: overMax.bytes },
    { key: fileSha, bytes: makeIndex(fileSha, THRESHOLD + 10, []).bytes },
    { key: fileSha, bytes: badShaBytes },
    { key: fileSha, bytes: extraBytes },
    { key: fileSha, bytes: makeIndex(await sha256Hex("other-file"), THRESHOLD + 10, chunks).bytes },
    { key: fileSha, bytes: encode(JSON.stringify(valid.value, null, 2)) },
    { key: fileSha, bytes: rawBytes("not json") },
  ];
  for (const item of candidates) {
    const response = await putObject(harness, "i", item.key, item.bytes);
    assert.equal(response.response.status, 422);
    assert.equal(response.json.error.code, "invalid_object");
  }
  const mismatchedKeyPut = await putObject(harness, "i", await sha256Hex("wrong-key"), valid.bytes);
  assert.equal(mismatchedKeyPut.response.status, 422);
});

test("超过 32 MiB 请求体返回 413 且不记账", async () => {
  const harness = await setupHarness();
  const tooBig = new Uint8Array(THRESHOLD + 1);
  const sha = await sha256Hex("too-big-key");
  const response = await harness.call("PUT", `/v1/objects/o/${sha}`, {
    token: harness.key,
    body: tooBig,
  });
  const { json } = await readJson(response);
  assert.equal(response.status, 413);
  assert.equal(json.error.code, "too_large");
  assert.equal(harness.env.ACCOUNT.entry("main").storage.rows("SELECT * FROM objects").length, 0);
});

test("配额硬顶、幂等不重复记账与删除释放", async () => {
  const harness = await setupHarness({ quotaDo: 10 });
  const bytesA = encode("123456");
  const shaA = await sha256Hex(bytesA);
  const bytesB = encode("78901");
  const shaB = await sha256Hex(bytesB);
  const putA = await putObject(harness, "o", shaA, bytesA);
  assert.equal(putA.response.status, 201);

  const putB = await putObject(harness, "o", shaB, bytesB);
  assert.equal(putB.response.status, 507);
  assert.equal(putB.json.error.code, "quota_exceeded");
  const missingHead = await harness.call("HEAD", `/v1/objects/o/${shaB}`, { token: harness.key });
  assert.equal(missingHead.status, 404);

  const putAAgain = await putObject(harness, "o", shaA, bytesA);
  assert.equal(putAAgain.response.status, 200);
  const rows = harness.env.ACCOUNT.entry("main").storage.rows("SELECT object_key, size_bytes FROM objects");
  assert.equal(rows.length, 1);
  assert.equal(Number(rows[0].size_bytes), bytesA.length);

  const del = await harness.call("DELETE", `/v1/objects/o/${shaA}`, { token: harness.key });
  assert.equal(del.status, 200);
  const putBAfterDelete = await putObject(harness, "o", shaB, bytesB);
  assert.equal(putBAfterDelete.response.status, 201);
});

test("R2 配额使用 QUOTA_R2_BYTES 并拒绝越界写入", async () => {
  const harness = await setupHarness({ mode: "r2", quotaR2: 5 });
  const bytes = encode("123456");
  const sha = await sha256Hex(bytes);
  const put = await putObject(harness, "o", sha, bytes);
  assert.equal(put.response.status, 507);
  assert.equal(put.json.error.code, "quota_exceeded");
  assert.equal(harness.env.R2_BUCKET.objects.size, 0);
  assert.equal(harness.env.ACCOUNT.entry("main").storage.rows("SELECT * FROM objects").length, 0);
});

test("并发上传同一对象只记一次账，配额竞争仅一个成功", async () => {
  const harness = await setupHarness({ quotaDo: 12 });
  const bytes = encode("123456");
  const sha = await sha256Hex(bytes);
  const [r1, r2] = await Promise.all([
    putObject(harness, "o", sha, bytes),
    putObject(harness, "o", sha, bytes),
  ]);
  assert.ok([200, 201].includes(r1.response.status));
  assert.ok([200, 201].includes(r2.response.status));
  const rows = harness.env.ACCOUNT.entry("main").storage.rows("SELECT object_key, size_bytes FROM objects");
  assert.equal(rows.length, 1);
  assert.equal(Number(rows[0].size_bytes), 6);

  const bytesB = encode("abcdef");
  const shaB = await sha256Hex(bytesB);
  const bytesC = encode("uvwxyz");
  const shaC = await sha256Hex(bytesC);
  const [b, c] = await Promise.all([
    putObject(harness, "o", shaB, bytesB),
    putObject(harness, "o", shaC, bytesC),
  ]);
  const statuses = [b.response.status, c.response.status].sort((x, y) => x - y);
  assert.deepEqual(statuses, [201, 507]);
  assert.equal(harness.env.ACCOUNT.entry("main").storage.rows("SELECT * FROM objects").length, 2);
});

test("对象路由鉴权与错误体不含密钥", async () => {
  const harness = createHarness();
  const sha = await sha256Hex("x");
  const unauth = await harness.call("GET", `/v1/objects/o/${sha}`, { token: "qk_wrong-secret-value" });
  const { text, json } = await readJson(unauth);
  assert.equal(unauth.status, 401);
  assert.deepEqual(json, { error: { code: "unauthorized", message: "unauthorized" } });
  assert.ok(!text.includes("qk_wrong"));
});
