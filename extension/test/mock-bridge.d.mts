export interface MockBridgeOptions {
  code?: string;
  library?: string | null;
  port?: number;
  inbox?: number;
  /** /v1/health 返回的协议版本，默认 3 */
  protocol?: number;
  /** /v1/capture/video 的字节上限，默认 1GB */
  maxVideoBytes?: number;
}

export interface MockCaptureRecord {
  at: number;
  kind: string;
  body: Record<string, unknown>;
  rawBody: string;
  /** kind=video 时的视频字节数 */
  bytes?: number;
  /** kind=video 时请求的 Content-Type */
  contentType?: string;
}

export interface MockBridge {
  port: number;
  code: string;
  captures: MockCaptureRecord[];
  pairRequests: string[];
  close(): Promise<void>;
}

export function startMockBridge(options?: MockBridgeOptions): Promise<MockBridge>;
