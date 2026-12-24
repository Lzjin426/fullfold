-- Fullfold 自部署云同步 D1 目录（最终一致投影 / 版本引用索引）。
-- 权威状态在 Durable Objects：
--   AccountDO  负责唯一账号、一次性配对码、按对象记账的配额与库注册；
--   LibraryDO  负责 head CAS 与原子提交日志；
--   BlobsDO    在未绑定 R2 时保存对象分片。
-- D1 只保存库目录与提交历史引用，供未来 GC / 运维查询；写入失败不影响同步正确性。

CREATE TABLE IF NOT EXISTS libraries (
  library_id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL,
  head_id TEXT,
  head_seq INTEGER,
  head_commit TEXT,
  head_tree TEXT,
  head_updated_ms INTEGER
);

CREATE INDEX IF NOT EXISTS idx_libraries_account
  ON libraries (account_id);

CREATE TABLE IF NOT EXISTS commit_history (
  library_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  head_id TEXT NOT NULL,
  commit_sha TEXT NOT NULL,
  tree_sha TEXT NOT NULL,
  parents_json TEXT NOT NULL,
  device TEXT NOT NULL,
  time_ms INTEGER NOT NULL,
  recorded_at_ms INTEGER NOT NULL,
  PRIMARY KEY (library_id, seq)
);

CREATE INDEX IF NOT EXISTS idx_commit_history_commit
  ON commit_history (commit_sha);
