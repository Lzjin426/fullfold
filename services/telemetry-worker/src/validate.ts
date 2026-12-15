// 严格校验匿名每日统计上报体：任何自由文本、路径、URL、标题或未知字段都拒绝。

import {
  ALLOWED_ARCH,
  ALLOWED_OS,
  COUNTER_KEYS,
  MAX_COUNTER_VALUE,
} from "./constants.ts";
import type { CounterKey } from "./constants.ts";
import type { DailyCounts, TelemetryPayload } from "./types.ts";

export type ValidationResult =
  | { ok: true; value: TelemetryPayload }
  | { ok: false; error: string };

const DAY_RE = /^\d{4}-\d{2}-\d{2}$/;
const UUID_V4_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;
const VERSION_RE = /^[0-9A-Za-z][0-9A-Za-z.+-]{0,31}$/;
const LOCALE_RE = /^[A-Za-z]{2,3}(?:-[A-Za-z0-9]{2,8}){0,2}$/;

const TOP_LEVEL_KEYS = new Set([
  "day",
  "install_id",
  "version",
  "os",
  "arch",
  "locale",
  "counts",
]);

export function isValidDay(value: unknown): value is string {
  if (typeof value !== "string" || !DAY_RE.test(value)) return false;
  const [year, month, day] = value.split("-").map(Number);
  if (year < 2000 || year > 2100) return false;
  if (month < 1 || month > 12 || day < 1 || day > 31) return false;
  const date = new Date(Date.UTC(year, month - 1, day));
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day
  );
}

export function isValidUuidV4(value: unknown): value is string {
  return typeof value === "string" && UUID_V4_RE.test(value);
}

export function isValidVersion(value: unknown): value is string {
  return typeof value === "string" && VERSION_RE.test(value);
}

export function isValidOs(value: unknown): value is string {
  return (
    typeof value === "string" &&
    (ALLOWED_OS as readonly string[]).includes(value)
  );
}

export function isValidArch(value: unknown): value is string {
  return (
    typeof value === "string" &&
    (ALLOWED_ARCH as readonly string[]).includes(value)
  );
}

export function isValidLocale(value: unknown): value is string {
  return typeof value === "string" && LOCALE_RE.test(value);
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

export function validateTelemetry(raw: unknown): ValidationResult {
  if (!isPlainObject(raw)) {
    return { ok: false, error: "body_must_be_object" };
  }
  for (const key of Object.keys(raw)) {
    if (!TOP_LEVEL_KEYS.has(key)) {
      return { ok: false, error: `unknown_field:${key}` };
    }
  }
  if (!isValidDay(raw.day)) {
    return { ok: false, error: "invalid_day" };
  }
  if (!isValidUuidV4(raw.install_id)) {
    return { ok: false, error: "invalid_install_id" };
  }
  if (!isValidVersion(raw.version)) {
    return { ok: false, error: "invalid_version" };
  }
  if (!isValidOs(raw.os)) {
    return { ok: false, error: "invalid_os" };
  }
  if (!isValidArch(raw.arch)) {
    return { ok: false, error: "invalid_arch" };
  }
  if (!isValidLocale(raw.locale)) {
    return { ok: false, error: "invalid_locale" };
  }
  if (!isPlainObject(raw.counts)) {
    return { ok: false, error: "invalid_counts" };
  }
  const allowed = new Set<string>(COUNTER_KEYS);
  for (const key of Object.keys(raw.counts)) {
    if (!allowed.has(key)) {
      return { ok: false, error: `unknown_counter:${key}` };
    }
  }
  const counts: DailyCounts = {
    app_open: 0,
    clip_save: 0,
    image_save: 0,
    export_quiet: 0,
    export_obsidian: 0,
    external_vault_open: 0,
    search_open: 0,
  };
  for (const key of COUNTER_KEYS) {
    const value = raw.counts[key as CounterKey];
    if (value === undefined) continue;
    if (
      typeof value !== "number" ||
      !Number.isInteger(value) ||
      value < 0 ||
      value > MAX_COUNTER_VALUE
    ) {
      return { ok: false, error: `invalid_counter:${key}` };
    }
    counts[key] = value;
  }
  return {
    ok: true,
    value: {
      day: raw.day,
      install_id: raw.install_id.toLowerCase(),
      version: raw.version,
      os: raw.os,
      arch: raw.arch,
      locale: raw.locale,
      counts,
    },
  };
}
