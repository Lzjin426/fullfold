// 扩展 ↔ 真桌面桥（fullfold-bridge + fullfold-core）联调测试。
//
// 与 integration.test.ts 的区别：那边连的是 Node 假桥，只验证协议形状；
// 这里用 `cargo build --example bridge_harness` 拉起**真 Rust 本地桥**和**真核心库**，
// 图库放在系统临时目录的隔离路径里、端口由内核随机分配（绝不碰 47800 与用户真实图库），
// 扩展侧用真实的 bridge.ts / payload.ts / captureFlow.ts 发送，最后直接读磁盘上的
// `item.json` 与落盘文件，验证整条链路的数据一致。
//
// 运行方式（check.py 会自动调用）：
//   cd extension && npm run test:real-bridge
// 已有同源 bridge_harness 时，设置 FULLFOLD_TEST_BRIDGE_HARNESS 为可执行文件路径以跳过构建。

import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { existsSync, readFileSync } from 'node:fs';
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import {
  checkUrl,
  fetchStatus,
  pairBridge,
  pollPairing,
  probeBridge,
  requestPairing,
  sendCapture,
  sendVideoCapture,
  sendVideoSession,
} from '../src/lib/bridge';
import { deliverCaptureWithReport } from '../src/lib/captureFlow';
import { planOfflineCapture } from '../src/lib/offlinePolicy';
import type { Notice } from '../src/lib/notify';
import { buildVideoPayload } from '../src/lib/video';
import {
  buildArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  sourceFromPage,
} from '../src/lib/payload';
import type {
  CapturePayload,
  ImagesCapturePayload,
} from '../src/lib/types';

const TEST_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(TEST_DIR, '..', '..');

/** workspace 唯一版本源：Cargo.toml 的 [workspace.package] version。 */
function workspaceVersion(): string {
  const cargo = readFileSync(path.join(REPO_ROOT, 'Cargo.toml'), 'utf8');
  const section = cargo.split('[workspace.package]')[1];
  const match = section?.match(/^\s*version\s*=\s*"([^"]+)"/m);
  if (!match) throw new Error('无法从 Cargo.toml 读取 [workspace.package] version');
  return match[1];
}

interface Harness {
  child: ChildProcessWithoutNullStreams;
  port: number;
  code: string;
  library: string;
  folderId: string;
  root: string;
  stderr: () => string;
}

interface StoredItem {
  dir: string;
  item: Record<string, unknown>;
}

/** 只构建一次；命中缓存后第二次运行只需百毫秒。 */
function buildHarness(): string {
  const manifest = path.join(REPO_ROOT, 'crates/bridge/Cargo.toml');
  const result = spawnSync(
    process.env.CARGO || 'cargo',
    [
      'build',
      '--example',
      'bridge_harness',
      '--manifest-path',
      manifest,
      '--locked',
      '--message-format=json-render-diagnostics',
    ],
    {
      cwd: REPO_ROOT,
      encoding: 'utf8',
      timeout: 600_000,
      maxBuffer: 64 * 1024 * 1024,
      env: process.env,
    },
  );
  if (result.error) {
    throw new Error(`无法启动 cargo 构建 bridge_harness：${result.error.message}`);
  }
  if (result.status !== 0) {
    throw new Error(`cargo 构建 bridge_harness 失败（退出码 ${result.status}）：\n${result.stderr}`);
  }
  for (const line of result.stdout.split('\n')) {
    if (!line.startsWith('{')) continue;
    try {
      const message = JSON.parse(line) as {
        reason?: string;
        target?: { name?: string; kind?: string[] };
        executable?: string | null;
      };
      if (
        message.reason === 'compiler-artifact' &&
        message.target?.name === 'bridge_harness' &&
        message.target.kind?.includes('example') &&
        message.executable
      ) {
        return message.executable;
      }
    } catch {
      // 非 JSON 行（例如 cargo 的提示）忽略
    }
  }
  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(REPO_ROOT, process.env.CARGO_TARGET_DIR)
    : path.join(REPO_ROOT, 'target');
  const fallback = path.join(
    targetDir,
    'debug',
    'examples',
    process.platform === 'win32' ? 'bridge_harness.exe' : 'bridge_harness',
  );
  if (!existsSync(fallback)) throw new Error(`找不到 bridge_harness 可执行文件：${fallback}`);
  return fallback;
}

function readHello(
  child: ChildProcessWithoutNullStreams,
  stderr: () => string,
): Promise<string> {
  return new Promise((resolve, reject) => {
    let buffer = '';
    const cleanup = (): void => {
      child.stdout.off('data', onData);
      child.off('exit', onExit);
    };
    const onData = (chunk: Buffer): void => {
      buffer += chunk.toString('utf8');
      const newline = buffer.indexOf('\n');
      if (newline < 0) return;
      cleanup();
      resolve(buffer.slice(0, newline).trim());
    };
    const onExit = (code: number | null): void => {
      cleanup();
      reject(new Error(`bridge_harness 未打印启动信息就退出（code=${code}）：${stderr()}`));
    };
    child.stdout.on('data', onData);
    child.once('exit', onExit);
  });
}

async function startHarness(binary: string): Promise<Harness> {
  const root = await mkdtemp(path.join(os.tmpdir(), 'fullfold-real-bridge-'));
  const libraryRoot = path.join(root, 'library');
  const home = path.join(root, 'home');
  const code = String(100000 + Math.floor(Math.random() * 900000));
  const child = spawn(binary, [], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: {
      ...process.env,
      // 隔离 HOME 与配置目录：测试绝不读写用户真实图库或正式设置。
      HOME: home,
      APPDATA: home,
      LOCALAPPDATA: home,
      XDG_CONFIG_HOME: home,
      FULLFOLD_BRIDGE_LIB: libraryRoot,
      FULLFOLD_BRIDGE_CODE: code,
    },
  });
  let stderr = '';
  child.stderr.on('data', (chunk: Buffer) => {
    stderr += chunk.toString('utf8');
  });
  let hello: {
    port: number;
    code: string;
    protocol: number;
    library: string;
    folder_id: string;
    root: string;
    edition?: string;
  };
  try {
    hello = JSON.parse(await readHello(child, () => stderr));
  } catch (error) {
    child.kill('SIGKILL');
    await rm(root, { recursive: true, force: true });
    throw error;
  }
  if (hello.port === 47800) {
    throw new Error('联调桥不应占用默认端口 47800');
  }
  return {
    child,
    port: hello.port,
    code: hello.code,
    library: hello.library,
    folderId: hello.folder_id,
    root: hello.root,
    stderr: () => stderr,
  };
}

/** 读取 harness 在收到 stdin 命令后打印的下一行 JSON 事件。 */
function readHarnessEvent(
  child: ChildProcessWithoutNullStreams,
  stderr: () => string,
): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    let buffer = '';
    const cleanup = (): void => {
      child.stdout.off('data', onData);
      child.off('exit', onExit);
    };
    const onData = (chunk: Buffer): void => {
      buffer += chunk.toString('utf8');
      const newline = buffer.indexOf('\n');
      if (newline < 0) return;
      cleanup();
      try {
        resolve(JSON.parse(buffer.slice(0, newline).trim()) as Record<string, unknown>);
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    };
    const onExit = (code: number | null): void => {
      cleanup();
      reject(new Error(`bridge_harness 提前退出（code=${code}）：${stderr()}`));
    };
    child.stdout.on('data', onData);
    child.once('exit', onExit);
  });
}

async function harnessCommand(
  harness: Harness,
  command: 'approve' | 'reject',
): Promise<Record<string, unknown>> {
  const pending = readHarnessEvent(harness.child, harness.stderr);
  harness.child.stdin.write(`${command}\n`);
  return pending;
}

async function stopHarness(harness: Harness): Promise<void> {
  if (harness.child.exitCode !== null) return;
  harness.child.stdin.end();
  const timeout = new Promise<void>((resolve) => setTimeout(resolve, 5_000));
  await Promise.race([once(harness.child, 'exit'), timeout]);
  if (harness.child.exitCode === null) harness.child.kill('SIGKILL');
  await rm(path.dirname(harness.root), { recursive: true, force: true });
}

/** 读库根下全部条目（`<root>/YYYY/YYYY-MM/<cap_*>/item.json`）。 */
async function readStoredItems(root: string): Promise<StoredItem[]> {
  const items: StoredItem[] = [];
  for (const year of await readdir(root, { withFileTypes: true })) {
    if (!year.isDirectory() || !/^\d{4}$/.test(year.name)) continue;
    const yearDir = path.join(root, year.name);
    for (const month of await readdir(yearDir, { withFileTypes: true })) {
      if (!month.isDirectory()) continue;
      const monthDir = path.join(yearDir, month.name);
      for (const entry of await readdir(monthDir, { withFileTypes: true })) {
        if (!entry.isDirectory() || !entry.name.startsWith('cap_')) continue;
        const dir = path.join(monthDir, entry.name);
        const jsonPath = path.join(dir, 'item.json');
        if (!existsSync(jsonPath)) continue;
        items.push({ dir, item: JSON.parse(await readFile(jsonPath, 'utf8')) });
      }
    }
  }
  return items;
}

function itemById(items: StoredItem[], id: string): StoredItem {
  const found = items.find((entry) => entry.item.id === id);
  if (!found) throw new Error(`图库里找不到条目 ${id}，现有：${items.map((i) => i.item.id).join(', ')}`);
  return found;
}

// ---- 生成合法 PNG（避免二进制夹具；不同颜色 = 不同 sha256） ----

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Buffer): number {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = CRC_TABLE[(crc ^ byte) & 0xff]! ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, 'ascii');
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])), 0);
  return Buffer.concat([head, data, crc]);
}

/** 2×2 纯色 RGBA PNG。 */
function makePng([r, g, b]: [number, number, number]): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(2, 0);
  ihdr.writeUInt32BE(2, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const row = Buffer.from([0, r, g, b, 255, r, g, b, 255]);
  const raw = Buffer.concat([row, row]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(raw)),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

function dataUrl(png: Buffer): string {
  return `data:image/png;base64,${png.toString('base64')}`;
}

/** 模拟 imageFetch 的本地化结果：把抓到的图片字节填进 data_base64。 */
function withInlineBytes<T extends CapturePayload>(payload: T, bytes: Map<string, Buffer>): T {
  const images = payload.images.map((image) => {
    const png = bytes.get(image.url);
    return png ? { ...image, data_base64: dataUrl(png) } : image;
  });
  return { ...payload, images } as T;
}

const RED = makePng([220, 30, 40]);
const GREEN = makePng([30, 180, 90]);
const BLUE = makePng([40, 90, 220]);
const AMBER = makePng([230, 160, 30]);
const PURPLE = makePng([150, 60, 220]);
const CYAN = makePng([40, 200, 210]);

let binary = '';
let bridge: Harness;
let token = '';

beforeAll(async () => {
  const existingHarness = process.env.FULLFOLD_TEST_BRIDGE_HARNESS?.trim();
  binary = existingHarness ? path.resolve(existingHarness) : buildHarness();
  bridge = await startHarness(binary);
  const pair = await pairBridge(bridge.port, bridge.code);
  if (!pair.ok) throw new Error(`联调前置配对失败：${pair.message}`);
  token = pair.token;
}, 900_000);

afterAll(async () => {
  if (bridge) await stopHarness(bridge);
});

describe('扩展 ↔ 真桌面桥联调（真 bridge + 真 core 临时图库）', () => {
  it('开机自检：health / status 来自真核心库，端口不是 47800', async () => {
    const probe = await probeBridge([bridge.port]);
    expect(probe.ok).toBe(true);
    if (!probe.ok) return;
    expect(probe.health.app).toBe('fullfold');
    expect(probe.health.protocol).toBe(4);
    expect(probe.health.capabilities?.video_capture).toBe(true);
    expect(probe.health.library).toBe(bridge.library);
    expect(probe.health.inbox).toBe(0);

    const status = await fetchStatus(bridge.port, token);
    expect(status.ok).toBe(true);
    if (!status.ok) return;
    expect(status.status.library).toBe(bridge.library);
    expect(status.status.inbox).toBe(0);
    // 期望值从 workspace 单一版本源读取：升版不用改测试，也不会放过错误版本串。
    expect(status.status.version).toBe(workspaceVersion());
    expect(status.status.folders).toEqual([
      { id: bridge.folderId, name: '联调文件夹', parent: null },
    ]);
    expect(status.status.tags).toEqual([]);
  });

  it('配对：错误配对码返回 bad_code，正确配对码换到可用 token', async () => {
    const wrong = await pairBridge(bridge.port, '000000');
    expect(wrong.ok).toBe(false);
    if (wrong.ok) return;
    expect(wrong.code).toBe('bad_code');
    expect(wrong.httpStatus).toBe(401);

    const again = await fetchStatus(bridge.port, token);
    expect(again.ok).toBe(true);
  });

  it('单图剪藏：走 captureFlow 真实投递，item.json 与原图字节完整落盘', async () => {
    const imageUrl = 'https://example.com/photos/red.png';
    const payload = withInlineBytes(
      buildImagesPayload(
        sourceFromPage('https://example.com/posts/one', '单图联调'),
        [{ url: imageUrl, alt: '红色封面', caption: '第一张', width: 2, height: 2 }],
        'cover',
        { tags: ['Design', ' design '], folders: [bridge.folderId], note: '  来自联调  ' },
      ),
      new Map([[imageUrl, RED]]),
    );
    expect(checkPayloadLimits(payload)).toBeNull();

    const notices: Array<{ notice: Notice; ok: boolean; tabId: number | null }> = [];
    const outcome = await deliverCaptureWithReport(payload, '存图', 7, {
      loadToken: async () => token,
      probeBridge: async () => {
        const probe = await probeBridge([bridge.port]);
        return probe.ok ? { ok: true, port: probe.port } : { ok: false };
      },
      sendCapture,
      enqueueOffline: async () => {
        throw new Error('真实桥可用时不应进入离线队列');
      },
      afterQueue: async () => {},
      clearToken: async () => {},
      checkLimits: checkPayloadLimits,
      announce: async (notice, _message, ok, tabId) => {
        notices.push({ notice, ok, tabId });
      },
    });
    expect(outcome.outcome).toBe('saved');
    expect(outcome.report?.accepted).toBe(1);
    expect(outcome.report?.items).toHaveLength(1);
    expect(notices).toHaveLength(1);
    expect(notices[0]).toMatchObject({ ok: true, tabId: 7 });

    const itemId = outcome.report!.items[0]!;
    const stored = itemById(await readStoredItems(bridge.root), itemId);
    expect(stored.item).toMatchObject({
      schema_version: 1,
      id: itemId,
      kind: 'image',
      status: 'filed',
      title: '红色封面',
      note: '来自联调',
      tags: ['design'],
      folders: [bridge.folderId],
      source_url: 'https://example.com/posts/one',
      ext: 'png',
      width: 2,
      height: 2,
      bytes: RED.length,
      original_filename: 'red.png',
    });
    expect(stored.item.sha256).toBe(sha256Hex(RED));
    expect((stored.item.palette as string[]).length).toBeGreaterThan(0);
    const original = await readFile(path.join(stored.dir, 'files', 'original.png'));
    expect(original.equals(RED)).toBe(true);

    const checked = await checkUrl(bridge.port, token, 'https://example.com/posts/one');
    expect(checked.ok).toBe(true);
    if (checked.ok) expect(checked.saved).toBe(true);
  });

  it('多图剪藏 + 去重：三张图各成一条，重发只计 duplicates', async () => {
    const urls = [
      'https://example.com/gallery/g.png',
      'https://example.com/gallery/b.png',
      'https://example.com/gallery/a.png',
    ];
    const payload = withInlineBytes(
      buildImagesPayload(
        sourceFromPage('https://example.com/gallery', '三图联调'),
        urls.map((url, index) => ({ url, alt: `图 ${index + 1}`, caption: '', width: 2, height: 2 })),
        'inline',
      ),
      new Map([
        [urls[0]!, GREEN],
        [urls[1]!, BLUE],
        [urls[2]!, AMBER],
      ]),
    );
    const first = await sendCapture(bridge.port, token, payload);
    expect(first.ok).toBe(true);
    if (!first.ok) return;
    expect(first.report.accepted).toBe(3);
    expect(first.report.duplicates).toBe(0);
    expect(first.report.items).toHaveLength(3);

    const storedAfterFirst = await readStoredItems(bridge.root);
    expect(storedAfterFirst).toHaveLength(4);
    for (const [index, id] of first.report.items.entries()) {
      const stored = itemById(storedAfterFirst, id);
      const png = [GREEN, BLUE, AMBER][index]!;
      expect(stored.item.kind).toBe('image');
      expect(stored.item.status).toBe('inbox');
      expect(stored.item.source_url).toBe('https://example.com/gallery');
      expect(stored.item.sha256).toBe(sha256Hex(png));
      expect((await readFile(path.join(stored.dir, 'files', 'original.png'))).equals(png)).toBe(true);
    }

    const second = await sendCapture(bridge.port, token, payload);
    expect(second.ok).toBe(true);
    if (!second.ok) return;
    expect(second.report.accepted).toBe(0);
    expect(second.report.duplicates).toBe(3);
    expect(second.report.items).toEqual([]);
    expect(await readStoredItems(bridge.root)).toHaveLength(4);
  });

  it('离线补存合成图失败：真桥以请求号缓存报告，换号后只补存残余图片', async () => {
    const goodUrl = 'https://example.com/photos/offline-good.png';
    // 失败请求走不支持的本地合成协议，不发网络请求。
    const brokenUrl = 'fixture://offline/offline-broken.png';
    const base = buildImagesPayload(
      sourceFromPage('https://example.com/offline-synthetic', '离线合成图重试'),
      [
        { url: goodUrl, alt: '好图', caption: '', width: 2, height: 2 },
        { url: brokenUrl, alt: '坏图', caption: '', width: 2, height: 2 },
      ],
      'inline',
    );
    // 用本用例独有的颜色，避免与前面用例已入库的 PNG 撞 sha256 被算成重复。
    const inlineGood = withInlineBytes(base, new Map([[goodUrl, makePng([17, 233, 91])]]));
    // 合成一张无法解码的坏图：真桥按真实下载链路返回 HTTP 200 + failed 报告。
    const payload = {
      ...inlineGood,
      images: inlineGood.images.map((image) =>
        image.url === brokenUrl
          ? { ...image, data_base64: 'data:image/png;base64,!!!!' }
          : image,
      ),
    } as ImagesCapturePayload;

    const before = (await readStoredItems(bridge.root)).length;
    const firstId = 'offline-e2e-original-batch';
    const first = await sendCapture(bridge.port, token, payload, firstId);
    expect(first.ok).toBe(true);
    if (!first.ok) return;
    expect(first.report.accepted).toBe(1);
    expect(first.report.duplicates).toBe(0);
    expect(first.report.failed).toHaveLength(1);
    expect(first.report.failed[0]!.url).toBe(brokenUrl);
    const failReason = first.report.failed[0]!.reason;
    expect(failReason.length).toBeGreaterThan(0);
    const afterFirst = (await readStoredItems(bridge.root)).length;
    expect(afterFirst).toBe(before + 1);

    const plan = planOfflineCapture(payload, first.report);
    expect(plan.status).toBe('partial');
    if (plan.status !== 'partial') return;
    expect(plan.reason).toContain(failReason);
    const residual = plan.residual as ImagesCapturePayload;
    expect(residual.images.map((image) => image.url)).toEqual([brokenUrl]);

    const stale = await sendCapture(bridge.port, token, residual, firstId);
    expect(stale).toEqual(first);
    expect(planOfflineCapture(residual, first.report).status).toBe('unknown');
    expect(await readStoredItems(bridge.root)).toHaveLength(afterFirst);

    const failedRetryId = 'offline-e2e-failed-residual';
    const retry = await sendCapture(bridge.port, token, residual, failedRetryId);
    expect(retry.ok).toBe(true);
    if (!retry.ok) return;
    expect(retry.report.accepted).toBe(0);
    expect(retry.report.duplicates).toBe(0);
    expect(retry.report.failed).toHaveLength(1);
    expect(retry.report.failed[0]!.url).toBe(brokenUrl);
    expect(retry.report.failed[0]!.reason).toBe(failReason);
    expect((await readStoredItems(bridge.root)).length).toBe(afterFirst);

    const retryPlan = planOfflineCapture(residual, retry.report);
    expect(retryPlan.status).toBe('failed');
    if (retryPlan.status !== 'failed') return;
    expect(retryPlan.reason).toContain(failReason);

    const repairedBytes = makePng([79, 157, 213]);
    const repaired = withInlineBytes(residual, new Map([[brokenUrl, repairedBytes]]));
    expect(await sendCapture(bridge.port, token, repaired, failedRetryId)).toEqual(retry);
    const repairedId = 'offline-e2e-repaired-residual';
    const recovered = await sendCapture(bridge.port, token, repaired, repairedId);
    expect(recovered).toMatchObject({ ok: true, report: { accepted: 1, duplicates: 0, failed: [] } });
    if (!recovered.ok) return;
    expect(await sendCapture(bridge.port, token, repaired, repairedId)).toEqual(recovered);
    const finalItems = await readStoredItems(bridge.root);
    expect(finalItems).toHaveLength(before + 2);
    expect(itemById(finalItems, first.report.items[0]!).item.sha256).toBe(sha256Hex(makePng([17, 233, 91])));
    expect(itemById(finalItems, recovered.report.items[0]!).item.sha256).toBe(sha256Hex(repairedBytes));
    // HTTP 200 全零报告必须保持待确认，不能被当作已存。
    expect(
      planOfflineCapture(residual, { accepted: 0, duplicates: 0, failed: [], items: [] }).status,
    ).toBe('unknown');
  });

  it('图片站拍摄参数：exif 随载荷入 item.json，空参数不落盘', async () => {
    const before = (await readStoredItems(bridge.root)).length;
    const exifUrl = 'https://images.unsplash.com/photo-1464822759023-fed622ff2c3b?ixid=rb';
    const payload = withInlineBytes(
      buildImagesPayload(
        sourceFromPage(
          'https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ',
          'snow capped mountains',
        ),
        [
          {
            url: exifUrl,
            alt: '山间清晨',
            caption: '摄影师：Kalen Emsley',
            width: 2,
            height: 2,
            author: 'Kalen Emsley',
            sourceUrl: 'https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ',
            exif: {
              camera: 'Canon EOS 5D Mark III',
              aperture: 'f/22',
              shutter: '1/200 s',
              iso: 640,
              focal: '50 mm',
            },
          },
        ],
        'cover',
      ),
      new Map([[exifUrl, PURPLE]]),
    );
    expect(checkPayloadLimits(payload)).toBeNull();

    const result = await sendCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(1);
    const stored = itemById(await readStoredItems(bridge.root), result.report.items[0]!);
    expect(stored.item).toMatchObject({
      kind: 'image',
      source_url: 'https://unsplash.com/photos/snow-capped-mountains-Bkci_8qcdvQ',
      exif: {
        camera: 'Canon EOS 5D Mark III',
        aperture: 'f/22',
        shutter: '1/200 s',
        iso: 640,
        focal: '50 mm',
      },
    });
    expect((stored.item.exif as Record<string, unknown>).lens).toBeUndefined();
    expect((await readStoredItems(bridge.root)).length).toBe(before + 1);

    // 没有拍摄参数的普通存图：不应写出空的 exif 字段。
    const plainUrl = 'https://example.com/photos/no-exif.png';
    const plain = await sendCapture(
      bridge.port,
      token,
      withInlineBytes(
        buildImagesPayload(sourceFromPage('https://example.com/plain', '无参数'), [
          { url: plainUrl, alt: '', caption: '', width: 2, height: 2 },
        ]),
        new Map([[plainUrl, CYAN]]),
      ),
    );
    expect(plain.ok).toBe(true);
    if (!plain.ok) return;
    const plainStored = itemById(await readStoredItems(bridge.root), plain.report.items[0]!);
    expect(plainStored.item.exif).toBeUndefined();
  });

  it('文章 + 内嵌图：内容、快照与本地图片全部落盘，重发计重复', async () => {
    const coverUrl = 'https://example.com/media/amber.png';
    const inlineUrl = 'https://example.com/media/blue.png';
    const payload = withInlineBytes(
      buildArticlePayload(
        {
          url: 'https://example.com/articles/real-bridge',
          title: '真桥文章',
          site: 'example.com',
          author: 'Alice',
          published_at: '2026-12-10',
          excerpt: '联调摘要',
        },
        {
          markdown:
            '# 真桥文章\n\n正文第一段。\n\n![封面](https://example.com/media/amber.png)\n\n![内嵌](https://example.com/media/blue.png)\n',
          html:
            '<!doctype html><html><head><title>真桥文章</title></head><body><h1>真桥文章</h1>' +
            '<p>正文第一段。</p>' +
            '<p><img src="https://example.com/media/amber.png" alt="封面"></p>' +
            '<p><img src="https://example.com/media/blue.png" alt="内嵌"></p></body></html>',
          text: '真桥文章 正文第一段。',
          cover: coverUrl,
          inlineImages: [inlineUrl],
        },
        { tags: ['Reading'], folders: [bridge.folderId], note: '文章备注' },
      ),
      new Map([
        [coverUrl, AMBER],
        [inlineUrl, BLUE],
      ]),
    );

    const result = await sendCapture(bridge.port, token, payload);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.report.accepted).toBe(1);
    const articleId = result.report.items[0]!;

    const stored = itemById(await readStoredItems(bridge.root), articleId);
    expect(stored.item).toMatchObject({
      kind: 'article',
      title: '真桥文章',
      tags: ['reading'],
      folders: [bridge.folderId],
      note: '文章备注',
      source_url: 'https://example.com/articles/real-bridge',
      author: 'Alice',
      published_at: '2026-12-10',
      status: 'filed',
    });
    expect(stored.item.cover).toMatch(/^files\/inline\/[0-9a-f]{8}\.png$/);
    expect((stored.item.failed_images as string[]) ?? []).toEqual([]);
    expect(stored.item.sha256).toBe(sha256Hex(Buffer.from(payload.article.markdown)));

    const markdown = await readFile(path.join(stored.dir, 'files', 'content.md'), 'utf8');
    expect(markdown).toContain('正文第一段。');
    expect(markdown).toContain(`![封面](${stored.item.cover})`);
    expect(markdown).toContain('![内嵌](files/inline/');
    expect(markdown).not.toContain('https://example.com/media/');

    const snapshot = await readFile(path.join(stored.dir, 'files', 'snapshot.html'), 'utf8');
    // 快照本身在 files/ 目录里，图片引用是相对它的路径（inline/…）。
    expect(snapshot).not.toContain('src="cover.png"');
    expect(snapshot.match(/src="inline\//g)?.length).toBe(2);
    expect(snapshot).not.toContain('https://example.com/media/');

    expect((await readFile(path.join(stored.dir, stored.item.cover as string))).equals(AMBER)).toBe(true);
    expect(existsSync(path.join(stored.dir, 'files', 'cover.png'))).toBe(false);
    const inlineFiles = await readdir(path.join(stored.dir, 'files', 'inline'));
    expect(inlineFiles.length).toBe(2);
    const inlineStored = await Promise.all(
      inlineFiles.map((name) => readFile(path.join(stored.dir, 'files', 'inline', name))),
    );
    expect(inlineStored.some((bytes) => bytes.equals(BLUE))).toBe(true);

    const duplicate = await sendCapture(bridge.port, token, payload);
    expect(duplicate.ok).toBe(true);
    if (!duplicate.ok) return;
    expect(duplicate.report.accepted).toBe(0);
    expect(duplicate.report.duplicates).toBe(1);
  });

  it('错误码：坏 token 401、超量图片 413、未知类型 422', async () => {
    const image = buildImagesPayload(sourceFromPage('https://example.com/errors', '错误码'), [
      { url: 'https://example.com/errors/a.png', alt: '', caption: '', width: 1, height: 1 },
    ]);

    const unauthorized = await sendCapture(bridge.port, 'deadbeef', image);
    expect(unauthorized.ok).toBe(false);
    if (unauthorized.ok) return;
    expect(unauthorized.code).toBe('unauthorized');
    expect(unauthorized.httpStatus).toBe(401);

    // 同一条真桥 401 走 captureFlow：必须清掉本地 token 并提示重新配对。
    let cleared = false;
    const flowNotices: Array<{ ok: boolean; tabId: number | null }> = [];
    const flow = await deliverCaptureWithReport(image, '存图', 9, {
      loadToken: async () => 'deadbeef',
      probeBridge: async () => ({ ok: true, port: bridge.port }),
      sendCapture,
      enqueueOffline: async () => {
        throw new Error('401 不应进入离线队列');
      },
      afterQueue: async () => {},
      clearToken: async () => {
        cleared = true;
      },
      checkLimits: checkPayloadLimits,
      announce: async (_notice, _message, ok, tabId) => {
        flowNotices.push({ ok, tabId });
      },
    });
    expect(flow.outcome).toBe('failed');
    expect(cleared).toBe(true);
    expect(flowNotices).toEqual([{ ok: false, tabId: 9 }]);

    const tooMany: ImagesCapturePayload = {
      ...image,
      images: Array.from({ length: 51 }, (_, index) => ({
        url: `https://example.com/errors/${index}.png`,
        alt: '',
        caption: '',
        width: 1,
        height: 1,
        role: 'inline' as const,
      })),
    };
    const tooLarge = await sendCapture(bridge.port, token, tooMany);
    expect(tooLarge.ok).toBe(false);
    if (tooLarge.ok) return;
    expect(tooLarge.code).toBe('payload_too_large');
    expect(tooLarge.httpStatus).toBe(413);

    const unknown = await sendCapture(bridge.port, token, {
      kind: 'unknown',
      source: sourceFromPage('https://example.com/errors', '未知类型'),
      images: [],
    } as unknown as CapturePayload);
    expect(unknown.ok).toBe(false);
    if (unknown.ok) return;
    expect(unknown.code).toBe('unsupported');
    expect(unknown.httpStatus).toBe(422);
  });
});

describe('方案 A 自动匹配（真 Rust 桥）', () => {
  it('请求 → 真桥待确认 → 桌面端允许 → 轮询拿到正式 token；拒绝不签发', async () => {
    const reqId = `req-real-${Date.now().toString(36)}`;
    const created = await requestPairing(bridge.port, reqId);
    expect(created.ok).toBe(true);
    if (!created.ok) return;
    expect(created.requestId).toBe(reqId);

    const pending = await pollPairing(bridge.port, reqId);
    expect(pending).toEqual({ ok: true, status: 'pending' });

    // 普通网页 Origin 即使伪造客户端头也会被真桥拒绝（CSRF 防护）。
    const forbidden = await fetch(`http://127.0.0.1:${bridge.port}/v1/pair/request`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Origin: 'https://evil.example',
        'X-Fullfold-Client': 'extension',
      },
      body: JSON.stringify({ request_id: 'req-evil-real-01', browser: 'chrome' }),
    });
    expect(forbidden.status).toBe(403);

    const approvedEvent = await harnessCommand(bridge, 'approve');
    expect(approvedEvent).toMatchObject({ event: 'approve', ok: true });

    let token = '';
    await vi.waitFor(
      async () => {
        const polled = await pollPairing(bridge.port, reqId);
        expect(polled.ok).toBe(true);
        if (!polled.ok) return;
        expect(polled.status).toBe('approved');
        token = polled.token ?? '';
      },
      { timeout: 4000, interval: 100 },
    );
    expect(token.length).toBe(64);
    const status = await fetchStatus(bridge.port, token);
    expect(status.ok).toBe(true);

    // 第二条：桌面端拒绝，轮询读到 rejected 且没有 token。
    const rejectId = `req-rej-${Date.now().toString(36)}`;
    const createdReject = await requestPairing(bridge.port, rejectId);
    expect(createdReject.ok).toBe(true);
    const rejectedEvent = await harnessCommand(bridge, 'reject');
    expect(rejectedEvent).toMatchObject({ event: 'reject', ok: true });
    const rejected = await pollPairing(bridge.port, rejectId);
    expect(rejected.ok).toBe(true);
    if (!rejected.ok) return;
    expect(rejected.status).toBe('rejected');
    expect(rejected.token).toBeUndefined();
  });
});

describe('视频端点（真 Rust 桥，M1 协议 4）', () => {
  it('视频元数据 → 202 job_id；小红书附带 need_session 触发会话转交', async () => {
    const payload = buildVideoPayload({
      pageUrl: 'https://www.xiaohongshu.com/explore/e2e',
      mediaUrl: 'https://sns-video.example.com/e2e.mp4',
      poster: 'https://sns-img.example.com/e2e.jpg',
      title: '真桥视频联调',
      platform: 'xiaohongshu',
      capturedAt: new Date('2026-12-12T20:00:00Z'),
    });
    const accepted = await sendVideoCapture(bridge.port, token, payload);
    expect(accepted.ok).toBe(true);
    if (!accepted.ok) return;
    expect(accepted.jobId.length).toBeGreaterThan(0);
    expect(accepted.needSession).toBe('xiaohongshu');

    const rejected = await sendVideoCapture(bridge.port, token, {
      ...payload,
      media_url: 'blob:https://www.xiaohongshu.com/e2e',
    });
    expect(rejected.ok).toBe(false);
    if (rejected.ok) return;
    expect(rejected.httpStatus).toBe(400);
  });

  it('一次性会话 → 204 不回显；真桥日志不含 Cookie 内容', async () => {
    const secret = 'web_session=E2E_SECRET_123; a1=E2E_SECRET_456';
    const result = await sendVideoSession(bridge.port, token, {
      platform: 'xiaohongshu',
      cookie_header: secret,
      expires_at: new Date(Date.now() + 60_000).toISOString(),
    });
    expect(result.ok).toBe(true);
    // 真桥只在 stderr 记录平台与字节数；等待子进程输出刷新后断言内容未泄漏。
    await new Promise((resolve) => setTimeout(resolve, 200));
    expect(bridge.stderr()).not.toContain('E2E_SECRET');
  });
});

function sha256Hex(bytes: Buffer): string {
  return createHash('sha256').update(bytes).digest('hex');
}
