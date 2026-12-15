//! 只声明 Worker 实际用到的最小 Cloudflare 运行时接口，避免离线测试依赖额外类型包。

export interface D1Meta {
  changes?: number;
}

export interface D1Result<T = Record<string, unknown>> {
  results?: T[];
  success?: boolean;
  meta?: D1Meta;
}

export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  first<T = Record<string, unknown>>(column?: string): Promise<T | null>;
  all<T = Record<string, unknown>>(): Promise<D1Result<T>>;
  run(): Promise<D1Result>;
}

export interface D1Database {
  prepare(query: string): D1PreparedStatement;
}

export interface Env {
  DB: D1Database;
  STATS_READ_TOKEN?: string;
  GITHUB_TOKEN?: string;
}

export interface ExecutionContext {
  waitUntil(promise: Promise<unknown>): void;
}

export interface CacheLike {
  match(request: Request | string): Promise<Response | undefined>;
  put(request: Request | string, response: Response): Promise<void>;
  delete?(request: Request | string): Promise<boolean>;
}

export interface Runtime {
  fetchImpl: (input: string, init?: Record<string, unknown>) => Promise<Response>;
  cache: CacheLike | undefined;
  now: () => Date;
}

export type CounterName = string;

export interface DailyCounts {
  app_open: number;
  clip_save: number;
  image_save: number;
  export_quiet: number;
  export_obsidian: number;
  external_vault_open: number;
  search_open: number;
}

export interface TelemetryPayload {
  day: string;
  install_id: string;
  version: string;
  os: string;
  arch: string;
  locale: string;
  counts: DailyCounts;
}
