import { t } from './i18n';
import type {
  BridgeFolder,
  BridgeHealth,
  BridgeStatus,
  CapturePayload,
  CaptureReport,
  CheckUrlResult,
  VideoCapturePayload,
  VideoSessionPayload,
  VideoSubmitResult,
} from './types';
import { detectBrowser } from './browser';
import { extensionEdition } from './edition';
const HOST = '127.0.0.1';

/** 契约 §1：正式版端口 47800–47809。 */
export const RELEASE_BRIDGE_PORTS: readonly number[] = Array.from({ length: 10 }, (_, i) => 47800 + i);

/**
 * 开发版（Fullfold Dev）端口 47810–47819。
 *
 * 开发版只探测开发端口，正式版只探测正式端口。两条线绝不互相回退。
 */
export const DEV_BRIDGE_PORTS: readonly number[] = Array.from({ length: 10 }, (_, i) => 47810 + i);

/** 依次探测：正式版端口段在前，开发版端口段在后。 */
export const BRIDGE_PORTS: readonly number[] = [...RELEASE_BRIDGE_PORTS, ...DEV_BRIDGE_PORTS];

export function bridgePortsForEdition(edition: ReturnType<typeof extensionEdition>): readonly number[] {
  return edition === 'dev' ? DEV_BRIDGE_PORTS : RELEASE_BRIDGE_PORTS;
}

export type BridgeErrorCode =
  | 'not_running'
  | 'network_error'
  | 'bad_code'
  | 'unauthorized'
  | 'no_library'
  | 'payload_too_large'
  | 'unsupported'
  | 'bad_request'
  | 'unavailable'
  | 'server_error'
  | 'forbidden'
  | 'rate_limited'
  | 'pair_pending'
  | 'extension_incompatible';

/** 单个候选端口的探活结论。 */
export type BridgePortState =
  | 'healthy'
  | 'timeout'
  | 'unreachable'
  | 'bad_payload'
  | 'http_error'
  /** 首次探活成功、二次确认失败（实例恰好在退出 / 换线）。 */
  | 'unstable';

export interface BridgePortReport {
  port: number;
  state: BridgePortState;
  /** `http_error` 时的 HTTP 状态码。 */
  status?: number;
}

export interface BridgeFailure {
  ok: false;
  code: BridgeErrorCode;
  message: string;
  httpStatus?: number;
  /** 桥返回的 JSON `error` 字段（如 too_large） */
  bridgeError?: string;
  /** `not_running` 时逐端口明细，便于区分「没开」与「开在别的线」。 */
  ports?: BridgePortReport[];
}

export type BridgeResult<T> = ({ ok: true } & T) | BridgeFailure;

const MESSAGES: Record<BridgeErrorCode, string> = {
  not_running: t('未检测到 Fullfold 桌面端，请先启动软件。'),
  network_error: t('与 Fullfold 的连接中断，请确认桌面端仍在运行。'),
  bad_code: t('配对码错误或已过期，请在 Fullfold 设置里重新生成。'),
  unauthorized: t('扩展尚未配对或令牌已失效，请重新输入配对码。'),
  no_library: t('桌面端尚未打开储存库，请先在 Fullfold 窗口里新建或打开一个库。'),
  payload_too_large: t('内容超过大小限制，请减少图片数量或换更短的页面。'),
  unsupported: t('Fullfold 不支持这种捕获类型。'),
  bad_request: t('请求格式有误。'),
  unavailable: t('桌面端视频模块尚未就绪，请稍后重试。'),
  server_error: t('Fullfold 内部错误，请稍后重试。'),
  forbidden: t('桌面端拒绝了这次连接请求。'),
  rate_limited: t('连接请求过于频繁，请稍等几秒再试。'),
  pair_pending: t('桌面端已有一条待确认的连接请求，请先在桌面端处理或稍后再试。'),
  extension_incompatible: t('插件版本过低，暂时无法剪藏，请更新浏览器插件。'),
};

export function bridgeFailure(code: BridgeErrorCode, httpStatus?: number): BridgeFailure {
  return { ok: false, code, message: MESSAGES[code], httpStatus };
}

const PROBE_TIMEOUT_MS = 500;
const REQUEST_TIMEOUT_MS = 45_000;
const MAX_BODY_BYTES = 64 * 1024 * 1024;

/** 运行时读取插件清单；非扩展环境（测试等）返回 undefined。 */
function readManifest(): { version?: string; version_name?: string } | undefined {
  try {
    return chrome.runtime.getManifest() as { version?: string; version_name?: string };
  } catch {
    return undefined;
  }
}

/** 协议与版本比较用的纯数字清单版本；非扩展环境（测试等）返回 undefined。 */
export function manifestVersion(): string | undefined {
  const version = readManifest()?.version;
  return typeof version === 'string' && version.trim().length > 0 ? version.trim() : undefined;
}

/** 面向用户展示的版本：优先 version_name（开发构建带 -dev 后缀），否则纯数字 version。 */
export function manifestDisplayVersion(): string | undefined {
  const manifest = readManifest();
  const versionName = manifest?.version_name;
  if (typeof versionName === 'string' && versionName.trim().length > 0) return versionName.trim();
  const version = manifest?.version;
  return typeof version === 'string' && version.trim().length > 0 ? version.trim() : undefined;
}

/**
 * 桌面端据此在设置页提醒旧版插件；拿不到版本时不发该头。
 * 浏览器标识让桥按浏览器分别记录版本（Chrome 更新后不会掩盖 Edge 的旧版）。
 */
function extensionHeaders(): Record<string, string> {
  const headers: Record<string, string> = { 'X-Fullfold-Browser': detectBrowser() };
  const version = manifestVersion();
  if (version) headers['X-Fullfold-Extension'] = version;
  return headers;
}

function urlFor(port: number, path: string): string {
  return `http://${HOST}:${port}${path}`;
}

/**
 * 带硬超时的请求：超时信号覆盖到响应体读取/解析完成后再清理定时器，
 * 服务端只发响应头却迟迟不结束 body 时也会 abort，不会永久挂起等待方。
 */
async function fetchWithTimeout<T>(
  url: string,
  init: RequestInit,
  timeoutMs: number,
  handle: (res: Response) => T | Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetch(url, { ...init, signal: controller.signal });
    return await handle(res);
  } finally {
    clearTimeout(timer);
  }
}

/** 读取 JSON 响应；格式错误照旧回退 null，但 abort 必须继续向上抛以映射成超时/网络错误。 */
async function jsonOrNull(res: Response): Promise<unknown> {
  try {
    return await res.json();
  } catch (error) {
    if ((error as { name?: string } | null)?.name === 'AbortError') throw error;
    return null;
  }
}

function isHealth(value: unknown): value is BridgeHealth {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  // 协议向后兼容：旧桌面端（>= 1）仍可存图/文章。
  return (
    v.app === 'fullfold' &&
    typeof v.protocol === 'number' &&
    Number.isInteger(v.protocol) &&
    v.protocol >= 1
  );
}

function mapHttpError(status: number, context: 'pair' | 'status' | 'capture'): BridgeFailure {
  switch (status) {
    case 400:
      return bridgeFailure('bad_request', 400);
    case 401:
      return bridgeFailure(context === 'pair' ? 'bad_code' : 'unauthorized', 401);
    case 409:
      return bridgeFailure('no_library', 409);
    case 413:
      return bridgeFailure('payload_too_large', 413);
    case 422:
      return bridgeFailure('unsupported', 422);
    case 426:
      return bridgeFailure('extension_incompatible', 426);
    case 503:
      return bridgeFailure('unavailable', 503);
    default:
      return bridgeFailure('server_error', status);
  }
}

export interface BridgeProbe {
  port: number;
  health: BridgeHealth;
}

interface PortProbeOutcome {
  state: BridgePortState;
  health?: BridgeHealth;
  status?: number;
}

/** 单次探活：只区分可达性、载荷是否为 Fullfold、以及 HTTP 失败。 */
async function probePort(port: number): Promise<PortProbeOutcome> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/health'),
      { method: 'GET' },
      PROBE_TIMEOUT_MS,
      async (res): Promise<PortProbeOutcome> => {
        if (!res.ok) return { state: 'http_error', status: res.status };
        const data = await jsonOrNull(res);
        if (!isHealth(data)) return { state: 'bad_payload' };
        return { state: 'healthy', health: data };
      },
    );
  } catch (error) {
    const name = (error as { name?: string } | null)?.name;
    return { state: name === 'AbortError' ? 'timeout' : 'unreachable' };
  }
}

/** 二次确认：首次失败再补一次探活，挡住实例启动/退出瞬间的半可用应答。 */
async function confirmPort(port: number): Promise<PortProbeOutcome> {
  let outcome = await probePort(port);
  if (outcome.state !== 'healthy') {
    outcome = await probePort(port);
  }
  return outcome;
}


/**
 * 多端口探测：先并行探活全部候选，再按固定优先级（入参顺序：正式版段在前、
 * 段内升序）绑定第一个健康端口，并对其二次确认后才返回。
 *
 * 绝不按「谁先应答」选端口：多个 Fullfold 实例并行时，先应答的是哪条线并不
 * 等价于应该连接的那条线。二次确认失败的候选（如实例恰好退出）自动回退到
 * 下一个健康候选；全部失败返回带逐端口明细的 `not_running`。
 */
export async function probeBridge(ports: readonly number[] = bridgePortsForEdition(extensionEdition())): Promise<BridgeResult<BridgeProbe>> {
  const outcomes = await Promise.all(
    ports.map(async (port) => ({ port, ...(await probePort(port)) })),
  );

  for (const candidate of outcomes) {
    if (candidate.state !== 'healthy') continue;
    const confirmed = await confirmPort(candidate.port);
    if (confirmed.state === 'healthy' && confirmed.health) {
      return { ok: true, port: candidate.port, health: confirmed.health };
    }
    // 二次确认失败：该端口在两次请求之间消失或异常，回退尝试下一候选。
    candidate.state = 'unstable';
    delete candidate.health;
  }

  // 端口明细只留在 `ports` 里供诊断用，不进用户可见文案。
  return {
    ok: false,
    code: 'not_running',
    message: MESSAGES.not_running,
    ports: outcomes.map(({ port, state, status }) =>
      status === undefined ? { port, state } : { port, state, status },
    ),
  };
}

export async function pairBridge(port: number, code: string): Promise<BridgeResult<{ token: string }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/pair'),
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', ...extensionHeaders() },
        body: JSON.stringify({ code, browser: detectBrowser() }),
      },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<{ token: string }>> => {
        if (!res.ok) return mapHttpError(res.status, 'pair');
        const data = await jsonOrNull(res);
        const token = (data as { token?: unknown } | null)?.token;
        if (typeof token === 'string' && token.length > 0) {
          return { ok: true, token };
        }
        return bridgeFailure('server_error', res.status);
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/** 方案 A 自动配对请求的轮询状态。 */
export type PairRequestPollStatus = 'pending' | 'approved' | 'rejected' | 'expired';

function pairingHeaders(json: boolean): Record<string, string> {
  return {
    ...(json ? { 'Content-Type': 'application/json' } : {}),
    // 显式声明扩展调用方：非浏览器环境（联调脚本）也满足桥的 CSRF 校验；
    // 浏览器里的普通网页会带 Origin，仍会被桥拒绝。
    'X-Fullfold-Client': 'extension',
    ...extensionHeaders(),
  };
}

/**
 * 方案 A：向当前桌面端创建一个待确认的自动配对请求。
 * 桌面端顶部会弹出温和确认条；用户点「允许」后通过 `pollPairing` 取回 token。
 */
export async function requestPairing(
  port: number,
  requestId: string,
): Promise<BridgeResult<{ requestId: string; expiresIn: number }>> {
  const version = manifestVersion();
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/pair/request'),
      {
        method: 'POST',
        headers: pairingHeaders(true),
        body: JSON.stringify({
          request_id: requestId,
          browser: detectBrowser(),
          ...(version ? { extension_version: version } : {}),
        }),
      },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<{ requestId: string; expiresIn: number }>> => {
        if (!res.ok) {
          if (res.status === 404) {
            return {
              ok: false,
              code: 'unsupported',
              message: t('当前桌面端版本不支持自动连接，请更新桌面端，或改用 6 位配对码连接。'),
              httpStatus: 404,
              bridgeError: 'not_found',
            };
          }
          if (res.status === 403) {
            return { ...bridgeFailure('forbidden', 403), bridgeError: 'forbidden_origin' };
          }
          if (res.status === 409) {
            return { ...bridgeFailure('pair_pending', 409), bridgeError: 'pair_request_pending' };
          }
          if (res.status === 429) {
            return { ...bridgeFailure('rate_limited', 429), bridgeError: 'rate_limited' };
          }
          return mapHttpError(res.status, 'pair');
        }
        const data = await jsonOrNull(res);
        const value = data as { request_id?: unknown; status?: unknown; expires_in?: unknown } | null;
        if (value?.status === 'pending') {
          return {
            ok: true,
            requestId: typeof value.request_id === 'string' && value.request_id ? value.request_id : requestId,
            expiresIn: typeof value.expires_in === 'number' && value.expires_in > 0 ? value.expires_in : 60,
          };
        }
        return bridgeFailure('server_error', res.status);
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/**
 * 方案 A：轮询自动配对结果。
 * 桌面端「允许」后返回 `approved` 与一次性签发的 token；拒绝/超时分别返回对应状态。
 */
export async function pollPairing(
  port: number,
  requestId: string,
): Promise<BridgeResult<{ status: PairRequestPollStatus; token?: string }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, `/v1/pair/request/${encodeURIComponent(requestId)}`),
      { method: 'GET', headers: pairingHeaders(false) },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<{ status: PairRequestPollStatus; token?: string }>> => {
        if (res.status === 404) {
          return { ok: true, status: 'expired' };
        }
        if (!res.ok) {
          if (res.status === 403) {
            return { ...bridgeFailure('forbidden', 403), bridgeError: 'forbidden_origin' };
          }
          return mapHttpError(res.status, 'status');
        }
        const data = await jsonOrNull(res);
        const value = data as { status?: unknown; token?: unknown } | null;
        if (
          value?.status === 'pending' ||
          value?.status === 'rejected' ||
          value?.status === 'expired'
        ) {
          return { ok: true, status: value.status };
        }
        if (value?.status === 'approved' && typeof value.token === 'string' && value.token.length > 0) {
          return { ok: true, status: 'approved', token: value.token };
        }
        return bridgeFailure('server_error', res.status);
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/**
 * 本地断开前的最尽力通知：只吊销当前出示 token 对应的配对，不影响其他浏览器。
 * 桌面端不可达/旧版不支持时调用方仍必须继续清空本浏览器本地 token。
 */
export async function disconnectToken(
  port: number,
  token: string,
): Promise<BridgeResult<{ disconnected: true }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/disconnect'),
      {
        method: 'POST',
        headers: { Authorization: `Bearer ${token}`, ...extensionHeaders() },
      },
      1_500,
      (res): BridgeResult<{ disconnected: true }> =>
        res.ok || res.status === 204
          ? { ok: true, disconnected: true }
          : mapHttpError(res.status, 'status'),
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

export async function fetchStatus(port: number, token: string): Promise<BridgeResult<{ status: BridgeStatus }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/status'),
      { method: 'GET', headers: { Authorization: `Bearer ${token}`, ...extensionHeaders() } },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<{ status: BridgeStatus }>> => {
        if (!res.ok) return mapHttpError(res.status, 'status');
        const data = await jsonOrNull(res);
        if (typeof data !== 'object' || data === null) {
          return bridgeFailure('server_error', res.status);
        }
        const v = data as Record<string, unknown>;
        const rawFolders = Array.isArray(v.folders) ? v.folders : [];
        const folders: BridgeFolder[] = rawFolders
          .filter((f): f is Record<string, unknown> => typeof f === 'object' && f !== null)
          .map((f) => ({
            id: typeof f.id === 'string' ? f.id : '',
            name: typeof f.name === 'string' ? f.name : '',
            parent: typeof f.parent === 'string' ? f.parent : null,
          }))
          .filter((f) => f.id.length > 0 && f.name.length > 0);
        const rawTags = Array.isArray(v.tags) ? v.tags : [];
        const tags = rawTags.filter((t): t is string => typeof t === 'string' && t.length > 0);
        const status: BridgeStatus = {
          library: typeof v.library === 'string' ? v.library : null,
          inbox: typeof v.inbox === 'number' ? v.inbox : 0,
          version: typeof v.version === 'string' ? v.version : '',
          folders,
          tags,
        };
        return { ok: true, status };
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

export async function checkUrl(
  port: number,
  token: string,
  url: string,
): Promise<BridgeResult<CheckUrlResult>> {
  try {
    const encoded = encodeURIComponent(url);
    return await fetchWithTimeout(
      urlFor(port, `/v1/check?url=${encoded}`),
      { method: 'GET', headers: { Authorization: `Bearer ${token}`, ...extensionHeaders() } },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<CheckUrlResult>> => {
        if (!res.ok) return mapHttpError(res.status, 'status');
        const data = await jsonOrNull(res);
        if (typeof data !== 'object' || data === null) {
          return bridgeFailure('server_error', res.status);
        }
        const v = data as Record<string, unknown>;
        return {
          ok: true,
          saved: Boolean(v.saved),
          id: typeof v.id === 'string' ? v.id : null,
        };
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

export async function sendCapture(
  port: number,
  token: string,
  payload: CapturePayload,
  requestId?: string,
): Promise<BridgeResult<{ report: CaptureReport }>> {
  const body = JSON.stringify(payload);
  if (new TextEncoder().encode(body).byteLength > MAX_BODY_BYTES) {
    return bridgeFailure('payload_too_large');
  }
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/capture'),
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
          ...(requestId ? { 'X-Fullfold-Capture-Id': requestId } : {}),
          ...extensionHeaders(),
        },
        body,
      },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<{ report: CaptureReport }>> => {
        if (!res.ok) return mapHttpError(res.status, 'capture');
        const data = await jsonOrNull(res);
        if (typeof data !== 'object' || data === null) {
          return bridgeFailure('server_error', res.status);
        }
        const v = data as Record<string, unknown>;
        if (typeof v.accepted !== 'number') {
          return bridgeFailure('server_error', res.status);
        }
        const report: CaptureReport = {
          accepted: v.accepted,
          duplicates: typeof v.duplicates === 'number' ? v.duplicates : 0,
          ...(typeof v.duplicate_skipped === 'number' ? { duplicate_skipped: v.duplicate_skipped } : {}),
          failed: Array.isArray(v.failed) ? (v.failed as CaptureReport['failed']) : [],
          items: Array.isArray(v.items) ? (v.items as string[]) : [],
          ...(Array.isArray(v.warnings)
            ? { warnings: (v.warnings as unknown[]).filter((item): item is string => typeof item === 'string') }
            : {}),
        };
        return { ok: true, report };
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/**
 * 视频封面登记（协议 4）：只发元数据，桌面端 202 受理并回 job_id。
 * `need_session` 非空时表示桌面端下载前需要一次性登录态。
 */
export async function sendVideoCapture(
  port: number,
  token: string,
  payload: VideoCapturePayload,
): Promise<BridgeResult<VideoSubmitResult>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/capture/video'),
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
          ...extensionHeaders(),
        },
        body: JSON.stringify(payload),
      },
      REQUEST_TIMEOUT_MS,
      async (res): Promise<BridgeResult<VideoSubmitResult>> => {
        if (!res.ok) return mapHttpError(res.status, 'capture');
        const data = await jsonOrNull(res);
        if (typeof data !== 'object' || data === null) {
          return bridgeFailure('server_error', res.status);
        }
        const v = data as Record<string, unknown>;
        if (typeof v.job_id !== 'string' || v.job_id.length === 0) {
          return bridgeFailure('server_error', res.status);
        }
        return {
          ok: true,
          jobId: v.job_id,
          needSession: typeof v.need_session === 'string' && v.need_session.length > 0 ? v.need_session : null,
        };
      },
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/**
 * 一次性登录态转交（协议 4）：成功为 204 无响应体，桥不回显任何内容。
 * 调用方只在「用户已同意 + 桌面端要求 need_session + 平台匹配」时调用。
 */
export async function sendVideoSession(
  port: number,
  token: string,
  payload: VideoSessionPayload,
): Promise<BridgeResult<{ accepted: true }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/v1/video/session-cookies'),
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
          ...extensionHeaders(),
        },
        body: JSON.stringify(payload),
      },
      REQUEST_TIMEOUT_MS,
      (res): BridgeResult<{ accepted: true }> =>
        res.ok ? { ok: true, accepted: true } : mapHttpError(res.status, 'capture'),
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

/**
 * 「在 Fullfold 中打开」：让桌面端定位到刚保存 / 已存在的条目。
 * 只发条目 ID（≤1KB）；桌面端未打开库时返回 `no_library`，旧版返回 `unavailable`。
 */
export async function openItem(
  port: number,
  token: string,
  id: string,
): Promise<BridgeResult<{ accepted: true }>> {
  try {
    return await fetchWithTimeout(
      urlFor(port, '/open-item'),
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
          ...extensionHeaders(),
        },
        body: JSON.stringify({ id }),
      },
      REQUEST_TIMEOUT_MS,
      (res): BridgeResult<{ accepted: true }> =>
        res.ok ? { ok: true, accepted: true } : mapHttpError(res.status, 'capture'),
    );
  } catch {
    return bridgeFailure('network_error');
  }
}

export function probeBridgeProtocol(probe: BridgeProbe): number {
  return probe.health.protocol;
}
