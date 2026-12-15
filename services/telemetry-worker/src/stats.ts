// /v1/stats 只读聚合：只输出聚合数字，绝不返回 install_id 或任何原始行。

import { COUNTER_KEYS, STATS_WINDOW_DAYS } from "./constants.ts";
import type { CounterKey } from "./constants.ts";
import type { D1Database, Runtime } from "./types.ts";

export interface DistributionRow {
  value: string;
  installs: number;
}

export interface RetentionCell {
  eligible: number;
  returned: number;
  rate: number | null;
}

export interface StatsResponse {
  generated_at: string;
  day: string;
  window_days: number;
  active: {
    dau_today: number;
    wau_7d: number;
    mau_30d: number;
  };
  dau_30d: Array<{ day: string; dau: number }>;
  retention: {
    next_day: RetentionCell;
    day_7: RetentionCell;
    day_30: RetentionCell;
  };
  distributions: {
    os: DistributionRow[];
    arch: DistributionRow[];
    version: DistributionRow[];
    locale: DistributionRow[];
  };
  feature_counts: Record<CounterKey, number>;
  update_checks: {
    total: number;
    daily_30d: Array<{ day: string; checks: number }>;
    by_version: Array<{ value: string; checks: number }>;
    by_os: Array<{ value: string; checks: number }>;
    by_arch: Array<{ value: string; checks: number }>;
  };
}

export function formatDay(date: Date): string {
  return date.toISOString().slice(0, 10);
}

export function addDays(day: string, delta: number): string {
  const [year, month, date] = day.split("-").map(Number);
  const shifted = new Date(Date.UTC(year, month - 1, date + delta));
  return formatDay(shifted);
}

function toInt(value: unknown): number {
  const num = Number(value);
  return Number.isFinite(num) ? Math.trunc(num) : 0;
}

function roundRate(returned: number, eligible: number): number | null {
  if (eligible <= 0) return null;
  return Math.round((returned / eligible) * 10000) / 10000;
}

async function allRows<T>(db: D1Database, sql: string, params: unknown[] = []): Promise<T[]> {
  const result = await db.prepare(sql).bind(...params).all<T>();
  return result.results ?? [];
}

async function distribution(
  db: D1Database,
  column: "os" | "arch" | "version" | "locale",
  from: string,
  to: string,
): Promise<DistributionRow[]> {
  const rows = await allRows<{ value: string; installs: number }>(
    db,
    `SELECT ${column} AS value, COUNT(DISTINCT install_id) AS installs
       FROM daily_usage
      WHERE day >= ? AND day <= ?
      GROUP BY ${column}
      ORDER BY installs DESC, value ASC`,
    [from, to],
  );
  return rows.map((row) => ({ value: String(row.value), installs: toInt(row.installs) }));
}

async function computeRetention(
  db: D1Database,
  today: string,
): Promise<StatsResponse["retention"]> {
  const rows = await allRows<{ install_id: string; day: string }>(
    db,
    "SELECT install_id, day FROM daily_usage ORDER BY install_id ASC, day ASC",
  );
  const activeDays = new Map<string, Set<string>>();
  const firstDay = new Map<string, string>();
  for (const row of rows) {
    const id = String(row.install_id);
    const day = String(row.day);
    let days = activeDays.get(id);
    if (!days) {
      days = new Set();
      activeDays.set(id, days);
      firstDay.set(id, day);
    }
    days.add(day);
  }
  const metrics: Array<[number, RetentionCell]> = [
    [1, { eligible: 0, returned: 0, rate: null }],
    [7, { eligible: 0, returned: 0, rate: null }],
    [30, { eligible: 0, returned: 0, rate: null }],
  ];
  for (const [id, first] of firstDay) {
    const days = activeDays.get(id)!;
    for (const [offset, cell] of metrics) {
      const target = addDays(first, offset);
      // 只有已经完整观察到该留存窗口的队列才计入分母。
      if (target <= today) {
        cell.eligible += 1;
        if (days.has(target)) cell.returned += 1;
      }
    }
  }
  for (const [, cell] of metrics) {
    cell.rate = roundRate(cell.returned, cell.eligible);
  }
  return { next_day: metrics[0][1], day_7: metrics[1][1], day_30: metrics[2][1] };
}

export async function buildStats(
  db: D1Database,
  runtime: Runtime,
): Promise<StatsResponse> {
  const now = runtime.now();
  const today = formatDay(now);
  const start30 = addDays(today, -(STATS_WINDOW_DAYS - 1));
  const start7 = addDays(today, -6);

  const dauRows = await allRows<{ day: string; dau: number }>(
    db,
    `SELECT day, COUNT(DISTINCT install_id) AS dau
       FROM daily_usage
      WHERE day >= ? AND day <= ?
      GROUP BY day
      ORDER BY day ASC`,
    [start30, today],
  );
  const dauByDay = new Map<string, number>();
  for (const row of dauRows) {
    dauByDay.set(String(row.day), toInt(row.dau));
  }
  const dau30d: Array<{ day: string; dau: number }> = [];
  for (let i = 0; i < STATS_WINDOW_DAYS; i += 1) {
    const day = addDays(start30, i);
    dau30d.push({ day, dau: dauByDay.get(day) ?? 0 });
  }
  const wauRow = await allRows<{ users: number }>(
    db,
    `SELECT COUNT(DISTINCT install_id) AS users
       FROM daily_usage
      WHERE day >= ? AND day <= ?`,
    [start7, today],
  );
  const mauRow = await allRows<{ users: number }>(
    db,
    `SELECT COUNT(DISTINCT install_id) AS users
       FROM daily_usage
      WHERE day >= ? AND day <= ?`,
    [start30, today],
  );

  const sumColumns = COUNTER_KEYS.map((key) => `COALESCE(SUM(${key}), 0) AS ${key}`).join(", ");
  const sumRow = await allRows<Record<string, unknown>>(
    db,
    `SELECT ${sumColumns} FROM daily_usage WHERE day >= ? AND day <= ?`,
    [start30, today],
  );
  const feature_counts = {} as Record<CounterKey, number>;
  for (const key of COUNTER_KEYS) {
    feature_counts[key] = toInt(sumRow[0]?.[key]);
  }

  const [os, arch, version, locale] = await Promise.all([
    distribution(db, "os", start30, today),
    distribution(db, "arch", start30, today),
    distribution(db, "version", start30, today),
    distribution(db, "locale", start30, today),
  ]);

  const retention = await computeRetention(db, today);

  const updateTotalRow = await allRows<{ total: number }>(
    db,
    "SELECT COALESCE(SUM(check_count), 0) AS total FROM daily_update_checks",
  );
  const updateDaily = await allRows<{ day: string; checks: number }>(
    db,
    `SELECT day, COALESCE(SUM(check_count), 0) AS checks
       FROM daily_update_checks
      WHERE day >= ? AND day <= ?
      GROUP BY day
      ORDER BY day ASC`,
    [start30, today],
  );
  const updateBy = async (column: "version" | "os" | "arch") => {
    const rows = await allRows<{ value: string; checks: number }>(
      db,
      `SELECT ${column} AS value, COALESCE(SUM(check_count), 0) AS checks
         FROM daily_update_checks
        GROUP BY ${column}
        ORDER BY checks DESC, value ASC`,
    );
    return rows.map((row) => ({ value: String(row.value), checks: toInt(row.checks) }));
  };
  const [by_version, by_os, by_arch] = await Promise.all([
    updateBy("version"),
    updateBy("os"),
    updateBy("arch"),
  ]);

  return {
    generated_at: now.toISOString(),
    day: today,
    window_days: STATS_WINDOW_DAYS,
    active: {
      dau_today: dauByDay.get(today) ?? 0,
      wau_7d: toInt(wauRow[0]?.users),
      mau_30d: toInt(mauRow[0]?.users),
    },
    dau_30d: dau30d,
    retention,
    distributions: { os, arch, version, locale },
    feature_counts,
    update_checks: {
      total: toInt(updateTotalRow[0]?.total),
      daily_30d: updateDaily.map((row) => ({
        day: String(row.day),
        checks: toInt(row.checks),
      })),
      by_version,
      by_os,
      by_arch,
    },
  };
}
