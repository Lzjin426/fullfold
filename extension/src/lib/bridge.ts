import type {
  BridgeFolder,
  BridgeHealth,
  BridgeStatus,
  CapturePayload,
  CaptureReport,
  CheckUrlResult,
} from './types';
import { encodeVideoMeta, MAX_VIDEO_BYTES, uploadErrorMessage, type VideoMeta } from './video';

const HOST = '127.0.0.1';

/** 契约 §1：正式版端口 47800–47809。 */
export const RELEASE_BRIDGE_PORTS: readonly number[] = Array.from({ length: 10 }, (_, i) => 47800 + i);

/**
 * 开发版（Fullfold Dev）端口 47810–47819。
 *
 * 正式版优先：两个版本同时运行时，剪藏仍然发给正式版；只有正式版没开时才连开发版。
 * 这样不会改变正式版用户的既有行为，也避免两个进程抢同一批端口。
 */
export const DEV_BRIDGE_PORTS: readonly number[] = Array.from({ length: 10 }, (_, i) => 47810 + i);

/** 依次探测：正式版端口段在前，开发版端口段在后。 */
export const BRIDGE_PORTS: readonly number[] = [...RELEASE_BRIDGE_PORTS, ...DEV_BRIDGE_PORTS];

export type BridgeErrorCode =
  | 'not_running'
  | 'network_error'
  | 'bad_code'
  | 'unauthorized'
  | 'no_library'
  | 'payload_too_large'
  | 'unsupported'
  | 'bad_request'
  | 'server_error'
  | 'video_capture_disabled';

export interface BridgeFailure {
  ok: false;
  code: BridgeErrorCode;
  message: string;
  httpStatus?: number;
  /** 桥返回的 JSON `error` 字段（如 not_video / too_large / video_capture_disabled） */
  bridgeError?: string;
}

export type BridgeResult<T> = ({ ok: true } & T) | BridgeFailure;

const MESSAGES: Record<BridgeErrorCode, string> = {
  not_running:
    '未检测到 Fullfold 桌面端（已探测端口 47800–47809 与开发版 47810–47819），请先启动 Fullfold。',
  network_error: '与 Fullfold 的连接中断，请确认桌面端仍在运行。',
  bad_code: '配对码错误或已过期，请在 Fullfold 设置里重新生成。',
  unauthorized: '扩展尚未配对或令牌已失效，请重新输入配对码。',
  no_library: 'Fullfold 还没有打开图库，请先在桌面端打开一个图库。',
  payload_too_large: '内容超过大小限制，请减少图片数量或换更短的页面。',
  unsupported: 'Fullfold 不支持这种捕获类型。',
  bad_request: '请求格式有误。',
  server_error: 'Fullfold 内部错误，请稍后重试。',
  video_capture_disabled: '桌面端已关闭视频收集，请在 Fullfold 设置里开启后再试。',
};

export function bridgeFailure(code: BridgeErrorCode, httpStatus?: number): BridgeFailure {
  return { ok: false, code, message: MESSAGES[code], httpStatus };
}

const PROBE_TIMEOUT_MS = 500;
const REQUEST_TIMEOUT_MS = 45_000;
const VIDEO_UPLOAD_TIMEOUT_MS = 30 * 60 * 1000;
const MAX_BODY_BYTES = 64 * 1024 * 1024;

function urlFor(port: number, path: string): string {
  return `http://${HOST}:${port}${path}`;
}

async function fetchWithTimeout(url: string, init: RequestInit, timeoutMs: number): Promise<Response> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetch(url, { ...init, signal: controller.signal });
  } finally {
    clearTimeout(timer);
  }
}

function isHealth(value: unknown): value is BridgeHealth {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  // 协议向后兼容：旧桌面端（1）仍可存图/文章，视频能力由调用方按 >= 3 判断。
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
    default:
      return bridgeFailure('server_error', status);
  }
}

export interface BridgeProbe {
  port: number;
  health: BridgeHealth;
}

export async function probeBridge(ports: readonly number[] = BRIDGE_PORTS): Promise<BridgeResult<BridgeProbe>> {
  for (const port of ports) {
    try {
      const res = await fetchWithTimeout(urlFor(port, '/v1/health'), { method: 'GET' }, PROBE_TIMEOUT_MS);
      if (!res.ok) continue;
      const data: unknown = await res.json().catch(() => null);
      if (isHealth(data)) {
        return { ok: true, port, health: data };
      }
    } catch {
      // 端口无人监听或超时，继续探测下一个
    }
  }
  return bridgeFailure('not_running');
}

export async function pairBridge(port: number, code: string): Promise<BridgeResult<{ token: string }>> {
  try {
    const res = await fetchWithTimeout(
      urlFor(port, '/v1/pair'),
      {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ code }),
      },
      REQUEST_TIMEOUT_MS,
    );
    if (!res.ok) return mapHttpError(res.status, 'pair');
    const data: unknown = await res.json().catch(() => null);
    const token = (data as { token?: unknown } | null)?.token;
    if (typeof token === 'string' && token.length > 0) {
      return { ok: true, token };
    }
    return bridgeFailure('server_error', res.status);
  } catch {
    return bridgeFailure('network_error');
  }
}

export async function fetchStatus(port: number, token: string): Promise<BridgeResult<{ status: BridgeStatus }>> {
  try {
    const res = await fetchWithTimeout(
      urlFor(port, '/v1/status'),
      { method: 'GET', headers: { Authorization: `Bearer ${token}` } },
      REQUEST_TIMEOUT_MS,
    );
    if (!res.ok) return mapHttpError(res.status, 'status');
    const data: unknown = await res.json().catch(() => null);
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
      video_capture_enabled: Boolean(v.video_capture_enabled),
    };
    return { ok: true, status };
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
    const res = await fetchWithTimeout(
      urlFor(port, `/v1/check?url=${encoded}`),
      { method: 'GET', headers: { Authorization: `Bearer ${token}` } },
      REQUEST_TIMEOUT_MS,
    );
    if (!res.ok) return mapHttpError(res.status, 'status');
    const data: unknown = await res.json().catch(() => null);
    if (typeof data !== 'object' || data === null) {
      return bridgeFailure('server_error', res.status);
    }
    const v = data as Record<string, unknown>;
    return {
      ok: true,
      saved: Boolean(v.saved),
      id: typeof v.id === 'string' ? v.id : null,
    };
  } catch {
    return bridgeFailure('network_error');
  }
}

export async function sendCapture(
  port: number,
  token: string,
  payload: CapturePayload,
): Promise<BridgeResult<{ report: CaptureReport }>> {
  const body = JSON.stringify(payload);
  if (new TextEncoder().encode(body).byteLength > MAX_BODY_BYTES) {
    return bridgeFailure('payload_too_large');
  }
  try {
    const res = await fetchWithTimeout(
      urlFor(port, '/v1/capture'),
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
        },
        body,
      },
      REQUEST_TIMEOUT_MS,
    );
    if (!res.ok) return mapHttpError(res.status, 'capture');
    const data: unknown = await res.json().catch(() => null);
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
      failed: Array.isArray(v.failed) ? (v.failed as CaptureReport['failed']) : [],
      items: Array.isArray(v.items) ? (v.items as string[]) : [],
    };
    return { ok: true, report };
  } catch {
    return bridgeFailure('network_error');
  }
}

export function probeBridgeProtocol(probe: BridgeProbe): number {
  return probe.health.protocol;
}

/** 实时取桥的协议版本；未运行返回 null。保存文章前用，避免用过期缓存做视频决策。 */
export async function probeVideoProtocol(): Promise<number | null> {
  const probe = await probeBridge();
  return probe.ok ? probe.health.protocol : null;
}

function parseReport(data: unknown): CaptureReport | null {
  if (typeof data !== 'object' || data === null) return null;
  const v = data as Record<string, unknown>;
  if (typeof v.accepted !== 'number') return null;
  return {
    accepted: v.accepted,
    duplicates: typeof v.duplicates === 'number' ? v.duplicates : 0,
    failed: Array.isArray(v.failed) ? (v.failed as CaptureReport['failed']) : [],
    items: Array.isArray(v.items) ? (v.items as string[]) : [],
  };
}

/**
 * POST /v1/capture/video：正文为整段原始视频字节，元数据放 `X-Fullfold-Meta`（UTF-8 JSON 的 base64）。
 * 403 video_capture_disabled 会带 bridgeError，调用方据此把总开关同步回关闭态。
 */
export async function sendVideoCapture(
  port: number,
  token: string,
  blob: Blob,
  meta: VideoMeta,
  mime: string = blob.type || 'video/mp4',
): Promise<BridgeResult<{ report: CaptureReport }>> {
  if (blob.size > MAX_VIDEO_BYTES) {
    return {
      ...bridgeFailure('payload_too_large', 413),
      bridgeError: 'too_large',
      message: uploadErrorMessage(413, 'too_large'),
    };
  }
  let res: Response;
  try {
    res = await fetchWithTimeout(
      urlFor(port, '/v1/capture/video'),
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${token}`,
          'Content-Type': mime,
          'X-Fullfold-Meta': encodeVideoMeta(meta),
        },
        body: blob,
      },
      VIDEO_UPLOAD_TIMEOUT_MS,
    );
  } catch {
    return { ...bridgeFailure('network_error'), message: uploadErrorMessage(undefined, undefined) };
  }

  const data: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const rawError = (data as { error?: unknown } | null)?.error;
    const bridgeError = typeof rawError === 'string' ? rawError : undefined;
    if (res.status === 403 && bridgeError === 'video_capture_disabled') {
      return {
        ...bridgeFailure('video_capture_disabled', 403),
        bridgeError,
        message: uploadErrorMessage(403, bridgeError),
      };
    }
    const failure = mapHttpError(res.status, 'capture');
    return { ...failure, bridgeError, message: uploadErrorMessage(res.status, bridgeError) };
  }
  const report = parseReport(data);
  if (!report) return bridgeFailure('server_error', res.status);
  return { ok: true, report };
}
