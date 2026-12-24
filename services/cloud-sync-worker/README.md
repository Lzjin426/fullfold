# Fullfold Cloud Sync Worker（自部署云同步服务端）

`services/cloud-sync-worker` 是 Fullfold v0.1.10 云同步的 **Cloudflare 自部署服务端**：
Workers + D1 + Durable Objects（`LibraryDO` / `AccountDO` / `BlobsDO`）+ 可选 R2。
服务端只理解冻结的同步对象信封与内容哈希，不理解 `item.json`、图库结构或业务 scope，原样保存字节。

- 零 npm 运行时依赖：`src/` 全部是纯 JS ESM，可被 Cloudflare Workers 直接加载，也可在 Node 24 下直接 `node --test`。
- 冻结协议与跨语言向量：`shared/protocol.json`、`shared/vectors.json` 与 Rust 侧
  `crates/core/src/sync/protocol.rs` 的常量、字段顺序、规范 JSON 与排序规则对齐。
- 不写日志、不读取/持久化 IP 与原始 UA；错误响应只含固定错误码与固定文案。

## 快速验证

```bash
cd services/cloud-sync-worker
node --test test/*.test.js
```

当前 34 个测试全部离线运行（真实 `node:sqlite` 驱动 D1/DO/Blobs，Fake R2 内存对象存储），
无需安装任何 npm 依赖，不访问真实 Cloudflare/GitHub 网络。

## 端点表

所有 JSON 响应为紧凑 UTF-8（无空格）；`Cache-Control: no-store`。

| 方法与路径 | 鉴权 | 成功响应 | 主要错误 |
|---|---|---|---|
| `GET /v1/health` | 无 | `200 {"ok":true,"service":"fullfold-cloud-sync","protocol":"fullfold-sync/1","storage":"r2"\|"do"}` | 405 |
| `POST /v1/setup` | `X-Setup-Token == SETUP_TOKEN` | `200 {"connection_key":"qk_..."}`（明文只返回这一次） | 403 `forbidden`；409 `already_initialized`；503 `setup_disabled` |
| `POST /v1/pairing-codes` | `Authorization: Bearer qk_...` | `201 {"code":"qp_...","expires_at_ms":<ms>}` | 401 `unauthorized`；429 `too_many_pairing_codes`（带 `Retry-After`/`retry_after_ms`） |
| `POST /v1/pair` | 无 | `200 {"connection_key":"qk_..."}` | 401 `pair_expired` / `pair_invalid`；503 `pair_unavailable` |
| `GET /v1/head` | `Bearer qk_` | `200 {"head":<Head>,"etag":"<head_id>"}` | 401；404 `no_head` |
| `PUT /v1/head` | `Bearer qk_` | `200 {"etag":"<head_id>"}` | 401；409 `conflict`（顶层附 `current`）；409 `invalid_parent`；422 `invalid_head`；413 `too_large` |
| `HEAD /v1/objects/<kind>/<sha>` | `Bearer qk_` | `200`，`Content-Length`、`ETag:"<sha>"`；不存在 `404` | 400 `invalid_object_key`；401 |
| `GET /v1/objects/<kind>/<sha>` | `Bearer qk_` | `200` 原始字节，`Content-Type: application/octet-stream` | 401；404 `not_found` |
| `PUT /v1/objects/<kind>/<sha>` | `Bearer qk_` | 首次 `201` / 幂等 `200`，`{"ok":true,"etag":"<sha>"}` | 400 `invalid_object_key`；413 `too_large`；422 `invalid_object`；507 `quota_exceeded` |
| `DELETE /v1/objects/<kind>/<sha>` | `Bearer qk_` | `200 {"ok":true}`（不存在也幂等成功） | 400；401 |

- 错误统一形状：`{"error":{"code":"...","message":"..."}}`；限流额外带 `error.retry_after_ms` 与 `Retry-After`。
- 鉴权失败固定 `401 {"error":{"code":"unauthorized","message":"unauthorized"}}`，不回显原因、密钥或配对码。
- 未知路由 `404 not_found`；已知路径错误方法 `405 method_not_allowed`。
- 错误码与状态完整表见 `shared/protocol.json` 的 `errors`。

### Head CAS 与提交校验

`PUT /v1/head` body：`{"head":<Head>,"expected_etag":<string|null>}`；`If-Match` 头存在时优先于 body
（支持裸值或带双引号 ETag）。缺少 `expected_etag` 且无 `If-Match` 不算 `null`，一律冲突。

- 无 head：仅 `expected_etag === null` 且 `head.seq === 1` 可写；否则 `409 conflict`，`current: null`。
- 已有 head：必须 `expected_etag === 当前 head_id` 且 `head.seq === 当前 seq + 1`；否则 `409 conflict`，顶层 `current` 为当前 Head。
- 写入前校验：Head 字段（`v=1`、`seq>=1`、`commit` 64 位小写 hex、`device`/`head_id` 非空等）；
  读取 `m/<head.commit>` 与 `t/<commit.tree>`，两者都必须存在并通过信封/规范 JSON/哈希校验；
  `commit.seq` 必须等于 `head.seq`；已有 head 时新 commit 的 `parents` 必须包含当前 head 的 commit。
  对象缺失或信封不合法返回 `422 invalid_head`；未基于当前 head 分叉返回 `409 invalid_parent`。
- 成功后在 `LibraryDO` 单个 SQLite 事务内同时更新 head 与追加 `commit_log`；并尽力写入 D1 目录投影。
- 并发 PUT 由 `LibraryDO` 串行队列 + SQLite 事务保证只有一个成功，其余收到带最新 `current` 的 409。

### 对象与配额

- 对象键：`o`（小 blob）、`c`（分块原始字节）、`i`（FileIndex，键是整文件 sha256）、`t`（Tree）、`m`（Commit）；
  路径严格 `<prefix>/<64 位小写 hex sha256>`，非法 kind/sha 返回 `400 invalid_object_key`。
- 请求体上限 32 MiB（`Content-Length` 与流式读取双截断，超限 `413 too_large`）。
- 信封校验规则（与 `crates/core/src/sync/protocol.rs` 对齐）：
  - `o`：内容 SHA-256 等于键；`c`：内容 SHA-256 等于键，且 1..8 MiB。
  - `i`：规范 JSON，字段 `v:1, kind:"chunked", sha256, size, chunk_size:8388608, chunks[{sha,size}]`；
    `sha256 == 键`，`32 MiB < size <= 1 GiB`，chunks 非空、非尾块恰好 8 MiB、尾块 1..8 MiB、总大小等于 `size`。
  - `t`：规范 JSON，`v:1, entries[{path,sha,size,chunked}]`，路径合法、按 UTF-8 字节序严格升序无重复，
    `chunked == (size > 32 MiB)`，`size <= 1 GiB`，内容哈希等于键。
  - `m`：规范 JSON，`v:1, format:1, enc:"none", seq>=1, tree/parents 为合法 sha256, device 非空, app 非空`，
    字段固定为 `v,seq,tree,parents,device,device_name,time_ms,message,enc,app,format`，内容哈希等于键。
  - 规范 JSON 要求紧凑、固定字段顺序、无未知字段，逐字节与 Rust `serde_json::to_vec` 输出一致。
- 幂等：对象不可变按内容寻址；已存在直接 `200`，不重复记账。
- 配额：按账号下不同对象键的字节数累计；默认无 R2（Blobs DO）4 GiB、启用 R2 9 GiB，
  可用 env `QUOTA_DO_BYTES` / `QUOTA_R2_BYTES` 覆盖。超限返回 `507 quota_exceeded` 且不写入。
  删除对象释放对应记账；并发同键上传只记一次。
- `DELETE` 仅用于释放空间/测试；不提供对象列举或 GC 接口。

## 认证与配对流程

1. 部署时用 `wrangler secret put SETUP_TOKEN` 写入至少 32 字节随机 Secret（例如 `openssl rand -hex 32`）。
2. 客户端调用 `POST /v1/setup` 携带 `X-Setup-Token`：
   - 服务端生成随机 `accountId`，用 `HKDF-SHA256(SETUP_TOKEN, salt="fullfold-sync/qk-derive/v1", info=accountId)` 派生 32 字节
     `qk_` 连接密钥（`qk_` + base64url，43 字符），**只持久化其 SHA-256 哈希**；`qk_` 明文仅在本次响应返回。
   - 仅首次成功；再次 setup 返回 `409 already_initialized`。
3. 已配对设备调用 `POST /v1/pairing-codes`（Bearer `qk_`）生成一次性 `qp_` 配对码（24 字节随机），
   服务端只存 `SHA-256(code)`；TTL 600000 ms（10 分钟）；每账号最多 8 个未使用且未过期码，超限 `429` 并带 `Retry-After`。
   过期未使用/已用配对码保留 24 小时后清理，保留期内仍返回 `pair_expired`/`pair_invalid`；活跃码上限只统计未使用且未过期码。
4. 新设备调用 `POST /v1/pair` 提交 `{"code":"qp_..."}`：`AccountDO` 串行原子校验哈希匹配、未使用、未过期，
   标记 `used_at_ms` 后返回当前 `qk_` 明文；重放/已用/未知/格式错 `401 pair_invalid`，过期 `401 pair_expired`。
   并发消费同一 `qp_` 仅一个成功。
5. 受保护端点只接受 `Authorization: Bearer qk_...`；服务端计算其 SHA-256 后在 `AccountDO` 恒定时间比较存储哈希。

> **重要：** `qk_` 由 `SETUP_TOKEN` 与随机 `accountId` 派生（`SETUP_TOKEN` 为 ≥32 字节随机值时得到 32 字节/256-bit 伪随机密钥），
> 服务端不保存任何形式的 `qk_` 明文（仅 SHA-256 哈希）；这样 `/v1/pair` 才能在不落明文的前提下返回当前 `qk_`。
> 因此 `SETUP_TOKEN` 必须保持高熵（≥32 字节随机）且在部署期间保持稳定；若更换/删除，
> 新配对返回 `503 pair_unavailable`（不会消耗配对码），已有 `qk_` 鉴权仍按哈希有效，重新 setup 仍禁用。
> `auth.js` 也提供 Basic 解析工具供多端复用，但本服务端 HTTP 端点只接受 Bearer。

## 部署步骤与绑定

`wrangler.toml` 已配置：

- `name = "fullfold-cloud-sync"`、`main = "src/index.js"`、`workers_dev = false`；
- D1 绑定 `DB` → 数据库 `fullfold-cloud-sync`，`migrations_dir = "migrations"`（含 `migrations/0001_init.sql`）；
- Durable Object 绑定 `LIBRARY` → `LibraryDO`、`ACCOUNT` → `AccountDO`、`BLOBS` → `BlobsDO`，
  `new_sqlite_classes` 启用 SQLite 存储；
- `[vars]`：`QUOTA_DO_BYTES = 4294967296`（4 GiB）、`QUOTA_R2_BYTES = 9663676416`（9 GiB）；
- 可选 R2 绑定 `R2_BUCKET`（默认注释，桶必须私有，不要开启公开访问）。

部署前（示例占位符，不含任何真实账号/密钥/域名）：

```bash
cd services/cloud-sync-worker
npx wrangler d1 create fullfold-cloud-sync
# 将输出 database_id 写入 wrangler.toml 替换占位值
npx wrangler d1 migrations apply fullfold-cloud-sync --remote
npx wrangler secret put SETUP_TOKEN     # ≥32 字节随机；绝不写进 wrangler.toml 或仓库
# 可选：按 wrangler.toml 注释创建私有 R2 桶并取消 [[r2_buckets]] 注释
# 按注释配置自有域名 routes 后：
npx wrangler deploy
```

### 存储模式与回落

- 绑定 `R2_BUCKET` 时对象写 R2，键为 `accounts/{account_id}/objects/{prefix}/{sha256}`，`GET /v1/health` 报 `storage:"r2"`。
- 未绑定 `R2_BUCKET` 时自动回落到 `BlobsDO`（每个 account 一个 DO 实例，键 `{prefix}/{sha256}`），
  对象按 512 KiB 分片写入 SQLite（`blob_objects` / `blob_parts`），避免大行限制；健康检查报 `storage:"do"`。
- 两种模式共用同一套对象校验、配额与 HTTP 契约；`Blob` 上限 32 MiB（超过走 8 MiB 分块与 `i` 清单，单文件上限 1 GiB）。

## 数据模型

### Durable Objects（权威状态）

| DO | 绑定与实例名 | SQLite 表 | 职责 |
|---|---|---|---|
| `AccountDO` | `ACCOUNT`，固定实例 `main` | `account`（唯一行）、`pairing_codes`、`objects`、`libraries` | 仅首次 setup；`qk_sha256` 鉴权恒定时间比较；配对码只在 DO 内串行原子消费；按对象键累计/释放配额；注册账号库 |
| `LibraryDO` | `LIBRARY`，实例名 `library_id` | `head`（唯一行）、`commit_log` | 串行 head CAS；读取并校验 `m/`、`t/` 信封与存在性；原子更新 head 并追加 commit 引用日志 |
| `BlobsDO` | `BLOBS`，实例名 `account_id` | `blob_objects`、`blob_parts` | 无 R2 时按 512 KiB 分片保存对象原始字节（`HEAD/GET/PUT/DELETE` 内部 hub） |

### D1（最终一致投影，非权威）

`migrations/0001_init.sql` 创建：

- `libraries`：`library_id`、`account_id`、`created_at_ms`、`updated_at_ms`、`head_id`、`head_seq`、`head_commit`、`head_tree`、`head_updated_ms`；
- `commit_history`：`library_id`、`seq`、`head_id`、`commit_sha`、`tree_sha`、`parents_json`、`device`、`time_ms`、`recorded_at_ms`。

D1 写入发生在 `AccountDO` setup / `LibraryDO` CAS 成功之后，失败被静默忽略；同步正确性、配额与 CAS 不依赖 D1。
D1 仅用于未来 GC、运维查询与版本引用档案；不存任何密钥哈希、配对码或请求 IP/UA。

## 安全边界

- 服务端单账号、单库模型（setup 仅一次），所有数据操作都经 `qk_` 鉴权；无对象列举、无跨账号入口。
- `SETUP_TOKEN` 只用于 setup 校验与 `qk_` 派生；`qk_`/`qp_` 的明文永不落盘（DO 存储仅 `qk_sha256` 与 `code_hash`）。
- 服务端不解析 Fullfold 业务 JSON，不信任客户端路径或 scope；只按对象信封与哈希校验并原样存储。
- 对象读取无目录列表；`HEAD`/`GET` 返回内容寻址 ETag；写入对象前已由内容哈希与信封验证保证不可变。
- 不写 `console` 日志；不读取 `CF-Connecting-IP` / `X-Forwarded-For` / `User-Agent`；
  错误体固定且不回显任何输入密钥或配对码。
- 配对码熵 192-bit、TTL 10 分钟、单次消费、最多 8 个活跃码；所有配对码/head/对象/配额变更均在对应 DO 内串行原子执行。
- 真实部署时请保持 R2/D1/Worker 私有配置，不在仓库写入任何真实账号、Token、域名或桶名。

## 与 Rust 客户端协议对齐

- `shared/protocol.json` 记录协议版本 `fullfold-sync/1`、对象键前缀、信封字段顺序、规范 JSON 规则、
  head CAS 语义、配对 TTL/码上限、配额默认值、端点与错误表。
- `shared/vectors.json` 由 Node 计算生成，包含 SHA-256 向量、对象键映射、Blob/Chunk/FileIndex/Tree/Commit/Head
  的规范 JSON 字节与哈希、Tree 中文/引号路径排序样例、SelfHosted 错误分类样例。
- 服务端测试会重新计算每条向量并逐字节校验；M4b 在 Rust 侧加入同向量对齐测试（本任务不改 `crates/`）。

## 未在本机验证

- 真实 Cloudflare Workers / D1 / Durable Objects / R2 账号部署与线上域名联调（需要真实账号与凭据，由后续部署步骤/真机验收完成）。
- 本机 Node 24 测试覆盖了 DO fetch 内部协议、SQLite 事务与 R2/Blobs 两种存储模式；wrangler 构建/部署由真实部署环境验证。
