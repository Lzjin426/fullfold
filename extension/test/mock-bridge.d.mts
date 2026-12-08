export interface MockBridgeOptions {
  code?: string;
  library?: string | null;
  port?: number;
  inbox?: number;
  protocol?: number;
  videoCaptureEnabled?: boolean;
}

export interface MockCaptureRecord {
  at: number;
  kind: string;
  body: Record<string, unknown>;
  rawBody: string;
}

export interface MockBridge {
  port: number;
  code: string;
  captures: MockCaptureRecord[];
  videoCaptures: Array<{ at: number; meta: Record<string, unknown>; bytes: number }>;
  readonly videoCaptureEnabled: boolean;
  setVideoCaptureEnabled(value: boolean): void;
  pairRequests: string[];
  close(): Promise<void>;
}

export function startMockBridge(options?: MockBridgeOptions): Promise<MockBridge>;
