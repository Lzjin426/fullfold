# Fullfold 云同步 · 手机只读目录契约（catalog + `qm_`）

适用版本：v0.1.10 之后、Android 接云批次。面向 Android 端、桌面端（catalog 发布方）、自部署 Worker 与
S3/WebDAV 后端实现。机器可读常量与向量见 `services/cloud-sync-worker/shared/protocol.json`
（`catalog`、`mobile`、`errors`、`endpoints`）与 `shared/vectors.json`（`catalog`）。

## 1. 总原则

- **catalog 是派生缓存，不是真源。** 真源始终是 `head → commit → tree → item.json/原件`。目录、分片、
  预览图可随时丢弃重建；任何缺失、损坏、版本不认识或旧服务端不支持，都安全跳过并回退既有路径，
  **绝不影响**主同步、删除、冲突与 30 天历史。
- **只增不改。** 既有 `Head`/`Tree`/`Commit`/`FileIndex` 字段、对象前缀 `o,c,i,t,m`、`/v1/head`、
  `/v1/objects/*`、`/v1/setup`、`/v1/pair`、`/v1/pairing-codes` 的语义与响应完全不变；仅新增只读
  `GET /v1/library`（服务端 `library_id`，供桌面构建 Worker catalog）与 `/v1/catalog`。
- **规范 JSON。** 所有 catalog JSON 与既有协议一致：UTF-8、紧凑无空白、字段序固定、数字为 JSON 安全整数、
  未知字段拒绝（`deny_unknown_fields`）。规范字节哈希即 `sha256_hex(canonical_bytes)`。

## 2. 发现与存储布局

| 后端 | 可变清单（最新 catalog） | 内容寻址分片 / 预览图 |
|---|---|---|
| 自部署 Worker | `GET/PUT /v1/catalog`（LibraryDO 内 CAS 持久化） | 既有 blob `o/<sha256>`，经 `/v1/objects/o/<sha256>` |
| S3 | 对象键 `catalog/manifest.json`（库前缀下，固定路径，覆盖写） | 既有 blob 前缀 `o/<sha256>` |
| WebDAV | 路径 `catalog/manifest.json`（库根目录下，PUT 覆盖写） | 既有 `o/<sha256>` |

- `library_id` 身份来源：**自部署 Worker** 上 catalog manifest/分片的 `library_id` 是 Worker 签发的
  服务端 `library_id`（桌面经 `GET /v1/library` 获取，与 `POST /v1/mobile/pair` 返回的 `library_id` 一致；
  桌面本地 `library.json` 的 id 不参与 Worker catalog 绑定，仅用于本地 `catalog-state.json` 路径）；
  **S3/WebDAV** 上为桌面本地库 `library_id`。

- 清单是**独立新对象/独立路由**，不写入也不要求 `Head`/`Tree` 新增字段；旧桌面客户端只读
  head→commit→tree，对 `catalog/manifest.json` 与新增 `o/` 对象无感。
- 分片与预览图复用 `o/` blob：与普通内容同样的哈希校验、分块/复用与配额规则，**不新增对象前缀/kind**。
- 发布顺序（桌面）：先上传预览图与分片 blob（`o/<sha256>`），全部成功后再写 manifest；manifest 永远不
  引用尚未上传的 blob。Worker 不校验分片存在/内容（避免把派生缓存变成强耦合），由读取端校验。

## 3. Catalog manifest

路径固定：`catalog/manifest.json`（Worker：`/v1/catalog`）。字段固定顺序、拒绝未知字段：

| 字段 | 类型 | 约束 |
|---|---|---|
| `v` | int | 必须为 `1`（catalog manifest 版本） |
| `library_id` | string | 非空，`^[A-Za-z0-9_-]{1,128}$`；必须等于当前连接/库身份 `library_id`（Worker：服务端签发 id；S3/WebDAV：桌面本地 id） |
| `item_count` | int | 安全整数 `>= 0`（目录内条目总数，含归档/回收站条目） |
| `generated_at_ms` | int | 安全整数 `>= 0`（生成时间 Unix 毫秒） |
| `shards` | array | 元素 `{sha256, bytes}`，最多 `4096` 项；`item_count == 0` 时必须为空，`> 0` 时非空 |

分片引用 `{ "sha256": "<64 hex>", "bytes": <int> }`：
- `sha256`：分片规范字节的 SHA-256；`bytes`：分片规范字节长度，`1..=33554432`（既有 32 MiB 单对象上限）。
- 同一 manifest 内 `sha256` 不得重复；分片数组顺序即分片内容顺序（按条目 `id` UTF-8 字节升序的连续区间）。

规范示例（紧凑 JSON，键序即字段序）：
```json
{"v":1,"library_id":"lib_alice","item_count":2,"generated_at_ms":1700000003000,"shards":[{"sha256":"620ba978ac4c77029f1299078adc28b5baada81c719503383e63bf43dc5bd8c5","bytes":751}]}
```

模型/校验规则（Worker `src/catalog.js`）：`validateCatalogManifest`、`canonicalCatalogManifestText`、
`catalogManifestEtag`。**`library_id` 绑定**：自部署 Worker 在 `PUT /v1/catalog` 强制
`manifest.library_id == 已认证连接的服务端 library_id`（由 `GET /v1/library` 暴露，与 `/v1/mobile/pair`
返回一致），不符返回 `422 invalid_catalog`；桌面发布 Worker catalog 时必须以该服务端 id 构建 manifest
与分片（本地状态文件路径仍按本地库 id）。S3/WebDAV 使用桌面本地 `library_id`，读取端必须自行比对，不符视为损坏并降级。

## 4. Catalog 分片（客户端契约）

分片按规范 JSON 序列化后作为 blob 存于 `o/<sha256(分片规范字节)>`。Worker 不解析分片；桌面写、Android 读，
双方按本节与 `validateCatalogShard` / `canonicalCatalogShardText` 校验。分片字段固定顺序：
`v, library_id, items`：
- `v`：分片版本，必须为 `1`。
- `library_id`：必须与本库 manifest/连接一致。
- `items`：数组，最多 `10000` 条；按 `id` 的 UTF-8 字节**严格升序**（同分片不得重复）；全局 `id` 唯一。
  单分片规范字节 ≤ 32 MiB（建议目标 256–512 KiB / 数百条，兼顾移动端请求数与首屏延迟）。

条目字段固定顺序：

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | string | 稳定条目 ID（`cap_` 等，`^[A-Za-z0-9_-]{1,128}$`） |
| `kind` | string | `image`｜`article`｜`video` |
| `title` | string | 列表/搜索标题 |
| `folders` | string[] | 文件夹 ID 列表（≤64 项，每项非空 ≤128 字符） |
| `tags` | string[] | 标签列表（≤128 项，每项非空 ≤128 字符） |
| `status` | string | `inbox`｜`filed`｜`archived` |
| `deleted` | bool | 是否在回收站 |
| `added_at_ms` | int | ≥0，缺失按 0 |
| `updated_at_ms` | int | ≥0，缺失回退 `added_at_ms`（两者均缺失按 0） |
| `bytes` | int | ≥0，已同步内容字节数（未知/未下载可 0）；`video` 取 `videos[].content_bytes` 首个非零合法值，否则回退条目 `bytes`（无则 0）；其余 `kind` 取条目 `bytes` |
| `sha256` | string\|null | 内容哈希 64 hex 或 `null` |
| `content_sha256` | string\|null | 视频等完整文件内容哈希或 `null` |
| `preview` | object\|null | 预览引用（见第 5 节）；无预览为 `null` |

正文与图片本体**不进入**目录；完整内容按需经 `head→commit→tree` 或 `sha256` 取用。

## 5. 预览对象

- 复用 `o/` blob 前缀：预览图原始字节存 `o/<sha256>`，与既有 blob 同样校验 `sha256(bytes) == key`。
- 分片条目 `preview` 固定字段序 `{sha256, bytes, w, h, format}`：
  - `sha256`：预览字节哈希；`bytes`：`1..=33554432`；`w`/`h`：正整数像素（`1..=65535`）。
  - `format`：`webp`｜`png`｜`jpeg`。
- 生成约束（桌面侧实现）：
  - 长边目标 256–512 px；**小图不放大**（`w <= 源宽`、`h <= 源高`，源图长边 <256 时保持原尺寸或等比例缩至源尺寸）；
    源图长边在 256–512 时不放大；大于 512 时等比缩至长边 512。
  - **透明图保留透明格式**：源图含 alpha/透明时只能输出 `webp` 或 `png`（保留透明通道），禁止转 `jpeg`；
    不透明图可用 `webp`/`jpeg`/`png`。
  - 视频只生成封面（`poster`/`cover`）预览，不同步视频本体；动效/透明源无法安全编码时回退静态首帧或 PNG。
- 预览是**可选淘汰对象**：手机可随时淘汰本地缓存并重新按 `sha256` 下载；不计入真源。
- 本期 Worker **不生成**缩略图/预览，仅定义契约与校验；桌面负责生成上传，Worker 按既有 blob 规则接收。

## 6. 版本与降级（发现规则）

- 发现顺序：Worker 端 `GET /v1/catalog`；S3/WebDAV 端 `GET <prefix>/catalog/manifest.json`。
- 读取端（手机/桌面只读）：
  1. 无 manifest（Worker `404 no_catalog`；旧 Worker 对 `/v1/catalog` 返回 `404 not_found`/`405`；
     S3/WebDAV 404）→ 视为「无目录」，降级 `head→commit→tree`（或旧图库限量分批，由产品降级策略决定）。
  2. manifest 非 JSON/字段不符/未知字段/`v != 1`/`library_id` 不符/分片引用非法 → 视为损坏，**跳过整个 catalog**
     并回退；`v > 1` 是未来版本，明确 skip（不得报错阻断）。
  3. 分片 `o/<sha>` 缺失（404）、长度 ≠ `bytes`、`sha256(字节) != sha256`、分片 JSON 校验失败或
     `library_id` 不符 → 该分片无效；可跳过该分片并标记目录不完整，或整体回退；绝不崩溃、绝不写回。
  4. 未知 `kind`/`status`/`format` 值或未来条目的额外信息：读者按版本策略处理（当前 `v=1` 严格拒绝未知字段）。
- 写回/发布端（桌面）：
  - 旧 Worker 不认 `/v1/catalog`（`404/405`）或 PUT 返回未知错误 → **静默跳过 catalog 上传**，主同步照常成功；
    已上传的 `o/<sha>` 分片/预览是无害内容寻址对象。
  - 旧桌面客户端不生成 catalog，也不读取；新桌面在旧库上首轮补生成（失败不阻断提交）。
  - Worker `PUT /v1/catalog` CAS 冲突（409，带 `current` 与 `etag`）：重新 GET，若 `current.library_id`
    相同且 `current.generated_at_ms >= 本地` 则放弃（他人已发布）；否则带当前 `etag` 重试，最多 3 次，
    仍失败则跳过，不影响主同步。
  - 库身份变化/重建库：旧 manifest `library_id` 不匹配即被读者忽略；新发布者直接 CAS 覆盖为新 manifest。
- 旧 Worker + 新手机：`POST /v1/mobile/pair` 返回 `404 not_found`/`405` 时，手机应提示服务端需升级、
  不发放凭据；旧 Worker 对 `qm_` 一律 `401 unauthorized`（不识别前缀）。

## 7. Worker 只读与 catalog 路由

认证：`Bearer qk_` 或有效 `Bearer qm_`（只读）；`qm_` 已吊销返回 `401 token_revoked`（先于白名单）。

### `GET /v1/library`
- `200`: `{"library_id":"<服务端签发 library_id>"}`；与 `POST /v1/mobile/pair` 返回的 `library_id` 相同。
- `401 unauthorized` / `401 token_revoked`；非 GET 方法：`qk_` → `405 method_not_allowed`，
  `qm_` 走白名单拒绝 → `403 forbidden_readonly`。
- 只读无副作用；旧 Worker 无此路由 → `404 not_found`（桌面据此按不支持跳过 catalog 发布）。

### `GET /v1/catalog`
- `200`: `{"manifest":<Manifest>,"etag":"<etag>"}`
- `404 no_catalog`：尚无清单。
- `401 unauthorized` / `401 token_revoked`。

### `PUT /v1/catalog`（仅 `qk_`）
请求体（紧凑或普通 JSON 均可，服务端规范化后存储；顶层未知键 `400 invalid_request`）：
```json
{"manifest": <Manifest>, "expected_etag": <string|null>}
```
或使用 `If-Match: "<etag>"`（优先于 body 中的 `expected_etag`）。
- 响应 `200`: `{"etag":"<etag>"}`；`etag = sha256_hex(canonical_manifest_bytes)`，相同 manifest 幂等同 etag。
- CAS 语义同 `/v1/head`：首次写入必须显式 `expected_etag: null`；更新必须匹配当前 etag。
  缺失 `expected_etag` 或值不匹配 → `409 conflict`，响应体
  `{"error":{"code":"conflict","message":"conflict"},"current":<Manifest|null>,"etag":<string|null>}`。
- `qm_` 调用 PUT → `403 forbidden_readonly`（已吊销则先返回 `401 token_revoked`）。
- 校验失败 → `422 invalid_catalog`；请求体超过 1 MiB → `413 too_large`。
- 旧 Worker 无此路由 → `404 not_found`（桌面按第 6 节跳过）。

## 8. 手机只读凭据 `qm_`

### 8.1 格式与安全边界
- 明文格式：`qm_` + 32 字节 CSPRNG base64url（无 padding），总计 46 字符，正则 `^qm_[A-Za-z0-9_-]{43}$`。
- `token_id`：`mt_` + 16 字节 base64url，正则 `^mt_[A-Za-z0-9_-]{22}$`；仅作标识，不可用于认证。
- 服务端只存 `sha256_hex(qm_)` 与元数据（`token_id`, `scope="read"`, `label`, `created_at_ms`,
  `last_used_at_ms`, `revoked_at_ms`）；**不存明文、不写日志、不出现在任何错误文案/列表响应**。
- 凭据按库绑定（`account_id` + `library_id`），`scope` 固定 `read`；每次请求校验绑定。
- 明文只在 `POST /v1/mobile/pair` 成功响应里返回一次；客户端应存入系统安全存储，通过
  `Authorization: Bearer qm_...` 发送，**禁止**放入 URL/查询串。
- 每账号最多 32 个未吊销令牌（达到上限 `429 too_many_mobile_tokens`）；可随时用 `qk_` 立即吊销。

### 8.2 `POST /v1/mobile/pair`（无需认证）
请求：`{"code":"qp_..."}`；可选 `"label": string`（≤64 字符，显示名）。`code` 与桌面
`POST /v1/pairing-codes` 发放的短码是**同一池**（TTL 10 分钟、一次性、每账号最多 8 个未使用）。
成功 `201`：
```json
{"token":"qm_...","token_id":"mt_...","scope":"read","library_id":"lib_...","created_at_ms":1700000000000}
```
错误：`401 pair_expired`（短码过期）、`401 pair_used`（短码已被手机或桌面消费）、
`401 pair_invalid`（未知/格式非法/账号未初始化）、`400 invalid_request`、`429 too_many_mobile_tokens`。
旧桌面 `POST /v1/pair` 保持不变：已用/未知短码仍返回 `401 pair_invalid`，过期返回 `401 pair_expired`，
成功返回 `{"connection_key":"qk_..."}`。

### 8.3 `GET /v1/mobile/tokens`（仅 `qk_`）
响应 `200`：
```json
{"tokens":[{"token_id":"mt_...","scope":"read","label":null,"created_at_ms":1700000000000,"last_used_at_ms":null,"revoked":false,"revoked_at_ms":null}]}
```
按 `created_at_ms` 降序、`token_id` 升序；包含已吊销项；**永不返回** `qm_` 明文或哈希。
`qm_` 调用 → `403 forbidden_readonly`；无/非法凭据 → `401 unauthorized`。

### 8.4 `DELETE /v1/mobile/tokens/{id}`（仅 `qk_`）
- 成功 `200`：`{"ok":true,"token_id":"mt_...","revoked":true,"revoked_at_ms":<ms>}`；重复吊销幂等并保留原
  `revoked_at_ms`。
- 未知或格式非法的 id → `404 token_not_found`；其他方法 → `405 method_not_allowed`；
  `qm_` 调用 → `403 forbidden_readonly`。
- 吊销后，该 `qm_` 的**任何**后续请求（含白名单路由与写路由）→ `401 token_revoked`。

### 8.5 默认拒绝白名单
`qm_` 只允许以下只读请求；其余**一切路由与方法**（含所有 `POST/PUT/DELETE`、`/v1/mobile/pair`、
`/v1/pairing-codes`、`/v1/mobile/tokens*`、`/v1/setup`、`PUT /v1/head`、`PUT /v1/catalog`、
`PUT/DELETE /v1/objects/*`、未知路径）一律 `403 forbidden_readonly`：

| 方法 | 路径 |
|---|---|
| GET | `/v1/health` |
| GET | `/v1/catalog` |
| GET | `/v1/head` |
| GET | `/v1/library` |
| HEAD | `/v1/objects/{kind}/{sha256}` |
| GET | `/v1/objects/{kind}/{sha256}` |

判定顺序：先认证/吊销（缺失/非法/未知 → `401 unauthorized`；已知但已吊销 → `401 token_revoked`），
再白名单（有效 `qm_` 但路由/方法不在表内 → `403 forbidden_readonly`）。`401` 仅用于未认证/无效/吊销；
`GET /v1/health` 无 Authorization 时仍公开 `200`。白名单内非法对象键（kind/sha 不合法）返回既有
`400 invalid_object_key`。

## 9. 新增错误码（`protocol.json.errors`）

| code | HTTP | message | 场景 |
|---|---|---|---|
| `token_revoked` | 401 | `token revoked` | 已知 `qm_` 已被吊销 |
| `pair_used` | 401 | `pair used` | 手机兑换时短码已被消费 |
| `forbidden_readonly` | 403 | `forbidden readonly` | 有效 `qm_` 访问非白名单路由/方法 |
| `no_catalog` | 404 | `no catalog` | 尚无 catalog manifest |
| `token_not_found` | 404 | `token not found` | 吊销未知/非法 token id |
| `invalid_catalog` | 422 | `invalid catalog` | manifest 形状/版本/库绑定/分片引用非法 |
| `too_many_mobile_tokens` | 429 | `too many mobile tokens` | 未吊销手机凭据达到上限（32） |

## 10. S3 / WebDAV 最小权限（占位）

- **S3**：只读凭据需且仅需 `s3:ListBucket`（限定该库前缀，若探测需要）与 `s3:GetObject`（对象范围
  `<prefix>/*`，覆盖 `head.json`、`catalog/manifest.json`、`o/*`、`c/m/t/i` 对象）；**不得授予**
  `s3:PutObject`、`s3:DeleteObject`、`s3:AbortMultipartUpload`、`s3:DeleteObjectVersion` 等写权限。
  具体 IAM/Bucket Policy JSON 与只读探测是否依赖 ListBucket 的最终结论由主控/核心 worker 在真实 MinIO
  验收后补全（占位）。
- **WebDAV**：使用服务端只读账号或只读共享目录，仅需 `PROPFIND`/`OPTIONS`/`HEAD`/`GET`；不授予
  `PUT`/`DELETE`/`MKCOL`/`MOVE`/`COPY`/`LOCK`。坚果云、Nextcloud、群晖等逐家支持情况与 350ms 限频下
  的探测请求数由后续真机实测补全（占位）；不支持只读账号的服务商仅保证 App 侧不写并在用户文档标注。

## 11. 兼容与验收要点

- 旧桌面/旧 Worker：既有 34+ 条 Worker 测试与 `crates/core/tests/sync_vectors.rs` 全绿是前提；
  `shared/vectors.json` 既有向量逐字节不变，新增 `catalog` 向量。
- 新增测试见 `services/cloud-sync-worker/test/catalog_mobile.test.js`：短码过期/已用/无效、白名单读写、
  默认拒绝、吊销与未知 401 区分、库绑定、`GET /v1/library`（qk_/qm_ 200 与配对一致、qm_ 写 403、
  非 GET 405、吊销 401 且不回显凭据）、catalog CAS/规范 JSON/哈希/库绑定、旧流程全回归、脱敏。
- 桌面 catalog 发布回归见 `crates/core/tests/sync_catalog_publish*.rs`：Worker 使用服务端 library_id
  构建 manifest/分片（状态仍按本地库路径）、旧 Worker 无 `/v1/library` 跳过、换远端/远端清空/指纹不符/
  `v != 1` 重传、同远端增量 0 重传。
- 内嵌 Worker 模块表 `crates/core/src/sync/cloudflare_deploy/worker_files.rs` 与 `src/*.js` 保持一致
  （新增 `src/catalog.js`、`src/mobile.js`）。
