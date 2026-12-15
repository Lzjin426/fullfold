-- Fullfold 匿名每日统计与更新检查中转（Cloudflare D1 / SQLite）
-- 红线：本 schema 没有任何 IP / 账号 / 路径 / 标题 / URL 字段。
-- `.fullfold/index.db` 之外的一切都只是可删重建的派生数据，这里的聚合表同理。

CREATE TABLE IF NOT EXISTS daily_usage (
  day TEXT NOT NULL,
  install_id TEXT NOT NULL,
  version TEXT NOT NULL DEFAULT '',
  os TEXT NOT NULL DEFAULT '',
  arch TEXT NOT NULL DEFAULT '',
  locale TEXT NOT NULL DEFAULT '',
  app_open INTEGER NOT NULL DEFAULT 0 CHECK (app_open >= 0),
  clip_save INTEGER NOT NULL DEFAULT 0 CHECK (clip_save >= 0),
  image_save INTEGER NOT NULL DEFAULT 0 CHECK (image_save >= 0),
  export_quiet INTEGER NOT NULL DEFAULT 0 CHECK (export_quiet >= 0),
  export_obsidian INTEGER NOT NULL DEFAULT 0 CHECK (export_obsidian >= 0),
  external_vault_open INTEGER NOT NULL DEFAULT 0 CHECK (external_vault_open >= 0),
  search_open INTEGER NOT NULL DEFAULT 0 CHECK (search_open >= 0),
  updated_at TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (day, install_id)
);

CREATE INDEX IF NOT EXISTS idx_daily_usage_day ON daily_usage (day);

-- 与匿名统计口径严格分离：只按（日期, 版本, 系统, 架构）聚合更新检查次数，
-- 不存 install_id，也不存 IP 明文。
CREATE TABLE IF NOT EXISTS daily_update_checks (
  day TEXT NOT NULL,
  version TEXT NOT NULL,
  os TEXT NOT NULL,
  arch TEXT NOT NULL,
  check_count INTEGER NOT NULL DEFAULT 0 CHECK (check_count >= 0),
  updated_at TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (day, version, os, arch)
);

CREATE INDEX IF NOT EXISTS idx_daily_update_checks_day ON daily_update_checks (day);

-- 跨机房共享的 latest.json 缓存：仅存已过滤的公开 release 清单，可删重建。
CREATE TABLE IF NOT EXISTS latest_release_cache (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  payload_json TEXT NOT NULL,
  fetched_at TEXT NOT NULL
);
