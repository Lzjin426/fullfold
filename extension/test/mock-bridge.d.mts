export interface MockBridgeOptions {
  code?: string;
  library?: string | null;
  port?: number;
  inbox?: number;
  protocol?: number;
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
  pairRequests: string[];
  close(): Promise<void>;
}

export function startMockBridge(options?: MockBridgeOptions): Promise<MockBridge>;
