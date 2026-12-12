export interface MockBridgeOptions {
  code?: string;
  library?: string | null;
  port?: number;
  inbox?: number;
  protocol?: number;
  edition?: string;
  extensionVersion?: string | null;
  /** 默认 true；false 时 /v1/health 广播 capabilities.video_capture = false。 */
  videoCapture?: boolean;
}

export interface MockCaptureRecord {
  at: number;
  kind: string;
  body: Record<string, unknown>;
  rawBody: string;
}

export interface MockVideoCaptureRecord {
  at: number;
  body: Record<string, unknown>;
}

/** 会话端点只记录平台与字节数；Cookie 内容绝不进入任何存储。 */
export interface MockSessionRecord {
  platform: string;
  bytes: number;
}

export interface MockBridge {
  port: number;
  code: string;
  captures: MockCaptureRecord[];
  pairRequests: string[];
  videoCaptures: MockVideoCaptureRecord[];
  sessionRequests: MockSessionRecord[];
  close(): Promise<void>;
}

export function startMockBridge(options?: MockBridgeOptions): Promise<MockBridge>;
