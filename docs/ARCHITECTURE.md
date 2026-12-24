# Fullfold 系统架构

> 状态：定稿｜与代码冲突时以代码为准

## 1. Workspace 分层图

```text
+-------------------+     HTTP/JSON (127.0.0.1:47800-47819)     +--------------------+
|  extension/ (MV3) | <---------------------------------------> | crates/bridge/     |
|  12+ SiteAdapter  |   6位配对码 + Bearer Token + v4 协议       | fullfold-bridge    |
+-------------------+                                           +---------+----------+
                                                                          |
+-------------------+     Backend trait + bg/ 异步通道                    v
| crates/app/       | <---------------------------------------> +--------------------+
| fullfold-app      |   UI / Reader / platform/{webview,caps}   | crates/core/       |
| (GPUI Desktop)    |                                           | fullfold-core      |
+---------+---------+                                           | item.json / FTS5   |
          | 复用 UI + 内存演示库                                 | sites / config     |
          v                                                     +---------+----------+
+-------------------+                                                     ^
| crates/web/       |                                                     | 直接调用
| fullfold-web      |                                           +---------+----------+
| (wasm32 demo)     |                                           | crates/cli/        |
+-------------------+                                           | fullfold-cli       |
                                                                +--------------------+
```

硬分层约束：`crates/core/` 是纯数据、站点表与配置引擎，严禁依赖 GPUI 或任何平台 UI；桌面端通过 `Backend` trait 解耦核心库，`crates/web/` 通过同一 `Backend` 接入内存演示后端（`web_demo.rs`）。

### 分层依赖与边界（`scripts/layers.py` 秒级静态门禁）

| 层 | 模块 | 允许依赖 | 禁止 / 约束 |
|---|---|---|---|
| L0 核心 | `crates/core` | 纯 Rust/第三方库（wasm 只编译契约类型） | 禁止依赖 `gpui*`、`fullfold-bridge/app/cli/web` 或 `crate::{ui,app,platform,state}`；`sync/**` 亦不依赖 GPUI 且不在 wasm 编译 |
| L1 通道 | `crates/bridge`、`crates/cli` | 只允许依赖 `fullfold-core` | 禁止反向依赖 app/UI；CLI 不得依赖 bridge |
| L2 桌面端 | `crates/app`：壳层 `platform/`、`bg/`、`state/`、`app/`、`update/`、`feedback/`；界面 `ui/` | 壳层可依赖 `fullfold-core`、`fullfold-bridge`、`gpui-kit` | `ui/**` 只经 `Backend` trait + `bg::Job/Msg` 收发，禁止直接写盘、起进程/联网、持有具体后端或自建 `Bg`、直接持久化设置（历史例外按 `scripts/layers_ratchet.json` 只降不涨）；云同步同样由 `bg/cloud_sync*` 后台调用核心 `sync`，`ui/` 只持 `state::cloud_sync` 与发消息 |
| L3 前端资产 | `crates/web`、`extension/` | `web` 复用 `fullfold-app/core`；扩展只经本地桥 HTTP | `web` 禁止直接依赖 bridge/cli；扩展不直接访问磁盘图库 |
| 独立服务端 | `services/cloud-sync-worker/` | Node 24 零运行时依赖：Workers + D1 + Durable Objects（可选 R2） | 只按冻结对象信封/哈希/CAS 校验并原样存字节，不解析 Fullfold 业务 JSON；不写日志、不采集 IP/UA；与 Rust 侧共享 `shared/protocol.json` + `shared/vectors.json` |

仓库卫生门禁 `scripts/hygiene.py`（R1–R9）继续负责文件体量棘轮、裸 `Command::new`、`ui/` 平台条件、重复遮罩/域名表、私有视觉样式、假锚点与快捷键测试接线；`scripts/layers.py` 专注跨 crate 依赖方向与 `ui/` 绕过 `Backend`/`bg` 的越界，两者互补不重复。

## 2. 核心数据流

1. **图库与剪藏持久化（单一真相源）**
   - 磁盘真相源只有图库目录 `YYYY/YYYY-MM/<id>/item.json` 与 `files/` 原始文件；`.fullfold/index.db`（SQLite + FTS5，兼容旧 `.tuxia/`）及其 `index.db-*` 派生文件（含统一图库锁 `index.db-library.lock`）、`cache/**` 均属可删重建派生层。完整磁盘布局、schema 常量与迁移规则见 [本地磁盘格式](FORMAT.md)。
   - 条目、`library.json` 元数据与索引维护共用统一图库锁 `index.db-library.lock` 的跨进程写事务（`library_txn.rs`，锁顺序、冲突重放与 `pending_folder_cleanup` 续作见 [FORMAT.md](FORMAT.md) / [CORE-API.md](CORE-API.md)）与原子写盘，旧 `library.lock` 仅兼容已有文件；新条目在 `staging/<id>/` 带 `owner.lock` 进程租约组装后发布，视频下载租约位于 `cache/video-downloads/<id>/<token>/` 且回收站移动先移目录后提交状态。维护打开按 OS 锁判活回收暂存/下载残留、按 `item_schema_files` 证据校验条目 schema 并续作文件夹清理；`Fullfold::open_read_only` 不建目录/锁文件、跳过迁移与回收，索引不可用时在内存重建，读失败条目保留重试与未验证信号。
   - 本机文件夹 / Quiet / Obsidian 图片的 Fullfold 标签只记在库内 `.fullfold/external-tags.json`；四来源统一搜图的 SQLite + FTS5 索引在 `.fullfold/cache/external-search.db`（可删重建，只索引图片文件名、所属文件夹名、仓库名与 Fullfold 标签，Apple 照片不建索引，绝不写外部目录）。
   - UI 操作发出 `bg::Job` → `bg/mod.rs` 后台线程执行 `Backend` → 通过 `Msg` 与容量 1 唤醒通道回推 UI，绝不阻塞主线程。
2. **浏览器捕获链路（扩展 ↔ 本地桥 ↔ 核心库）**
   - 扩展弹窗使用独立的 `extension/src/popup/popup.css`，与桌面端按语义对齐。扩展按 `extension/src/lib/sites/registry.ts` 匹配 12 个站点适配器（未命中回退 Defuddle 活 DOM 提取），在浏览器上下文内直拉防盗链图片并经 `payload.ts` 预检限额。
   - 经 `127.0.0.1` 探测正式版 `47800–47809`（回退开发版 `47810–47819`），`crates/bridge/` 鉴权验限额后交 `crates/core/src/capture.rs` 去重落盘；站点域名与防盗链 Referer 唯一真相源在 `crates/core/src/sites.rs`。
3. **阅读器、离线快照与大图渲染**
   - 正文 Markdown 走 `ui/reader/` + `ui/reader_blocks.rs`；离线快照经 `core/src/snapshot.rs` 去脚本保样式，桌面端由 `platform/webview/` 以自定义协议 `fullfold://localhost/` 挂载到 Windows WebView2 / macOS WKWebView（Linux/Wasm 空桩实现同一 `NativeWebView` 契约并在测试期强制编译）。
   - 图片按显示档位取缩略图（256/512/1024）并经 `image_cache.rs`（`BudgetedImageCache` 按字节 LRU 淘汰释放纹理）；动图统一走静态首帧（不透明 JPEG，透明图输出无损 PNG）。
4. **Quiet.md 双向集成**
   - `bg/quiet_sync/` + `quiet_cli/`（经 `platform::process::run_capture` 调用本机 `quiet` CLI）完成 DocxXML 四色原位高亮导出、批注锚定回推与版本快照扫描；`core/src/quiet_gallery.rs` 提供 Quiet 仓库只读图片索引。
5. **跨平台隔离、共享配置与自动更新**
   - `Edition`、`AppSettings`（含 `.tuxia` 正式版迁移）、引擎目录与阅读排版预设统一收口 `crates/core/src/config/`；子进程（Windows 自动 `CREATE_NO_WINDOW`）、系统壳层、平台能力快照（`caps.rs`）与原生 WebView 全部收口 `crates/app/src/platform/`。
   - `update.rs` / `update_install.rs` 负责版本探测、校验下载与平台安装；开发版（`Fullfold Dev`）彻底隔离 `fullfold-dev` 配置/日志/端口并关闭自动更新。
6. **云同步（v0.1.10，S3 / WebDAV / Cloudflare 自部署）**
   - 核心 `crates/core/src/sync/**` 负责内容寻址对象协议（`o/`、`c/`、`i/`、`t/`、`m/` + `head.json`）、`SyncRemote` 三后端适配（S3 / WebDAV / 自部署）、`SyncEngine` 快照/三方合并/头部 CAS、冲突与 10 秒撤销、版本历史恢复、首次备份、视频开关、墓碑与 Cloudflare 一键自部署客户端；本机状态、冲突、备份与连接配置全部落在库外 `<config_dir>/sync/`，密钥只进系统凭据库。
   - 桌面端由 `bg/cloud_sync*` 串行执行同步/部署/冲突/历史任务并回推 `Msg`；`state/cloud_sync/**` 持界面状态模型，`ui/settings/cloud_sync/**`、`ui/reader/cloud_conflict*` 与版本历史弹窗只渲染状态并派发后台任务，不直接联网或持有密钥。
   - 自部署服务端 `services/cloud-sync-worker/**` 为 Node 24 零运行时依赖的 Cloudflare Workers + D1 + Durable Objects（`AccountDO` 首次 setup/配对/配额、`LibraryDO` 串行 head CAS、`BlobsDO` 无 R2 时分片存储，可选 R2）；Worker 与 Rust 客户端共享 `shared/protocol.json`（协议/限额/端点/错误表）与 `shared/vectors.json`（跨语言规范 JSON 与哈希向量），一键部署会把 Worker 模块与 `protocol.json` 一并内嵌，上传前把 `protocol.json` 内联进 `src/constants.js` 并跳过独立 JSON 模块（Cloudflare raw module 不接受 `application/json`）。

## 3. Module Map

| 目录 / 模块 | 职责 | 唯一真相源源码 | 按需专题文档 |
|---|---|---|---|
| `crates/core/src/` | 数据模型、库目录、SQLite/FTS5、缩略图、捕获、快照清洗、Quiet 导出/图库、视频管线（含下载租约）、回收站一致性、统一图库锁写事务、条目 schema 证据与暂存租约 | `api.rs`、`capture.rs`、`index.rs`、`snapshot.rs`、`library_txn.rs`、`staging.rs`、`video/mod.rs` | `docs/CORE-API.md`、`docs/FORMAT.md` |
| `crates/core/src/sync/**` | 云同步协议对象与规范 JSON/分块、`SyncRemote` 与 S3/WebDAV/自部署适配、三方合并与冲突/撤销、版本历史、视频开关与墓碑、库外状态/首次备份/基线缓存、Cloudflare 一键自部署客户端 | `sync/{protocol,remote,engine,merge,conflict,history,snapshot,state,video,selfhost,cloudflare_deploy}/`、`sync/{s3,webdav}.rs` | `docs/CORE-API.md`、`docs/FORMAT.md` §13 |
| `crates/app/src/bg/cloud_sync*`、`app/cloud_sync*`、`state/cloud_sync/**`、`ui/settings/cloud_sync/**`、`ui/reader/cloud_conflict*` | 云同步后台执行/部署续跑/消息、主窗口协调与冲突卡、界面状态模型与设置页/连接表单/配对/部署进度/版本历史弹窗 | `bg/{cloud_sync,cloud_sync_ops,cloud_sync_runtime,cloud_sync_deploy*,cloud_sync_selfhost,cloud_sync_msgs}.rs`、`state/cloud_sync/{config,model,status,selfhost,m3c_state,conflict_view}.rs`、`ui/reader/cloud_conflict*.rs`、`ui/cloud_history.rs` | `docs/CORE-API.md`、`docs/FORMAT.md` §13 |
| `services/cloud-sync-worker/**` | Cloudflare 自部署云同步服务端：Node 24 零运行时依赖 Workers + D1 + Durable Objects（可选 R2），对象信封/哈希/配额校验、head CAS 与配对鉴权；与客户端共享 `shared/protocol.json` + `shared/vectors.json` | `src/{index,auth,account,head,blobs,objects,errors,constants}.js`、`shared/protocol.json`、`shared/vectors.json`、`wrangler.toml` | `services/cloud-sync-worker/README.md`、`docs/FORMAT.md` §13 |
| `crates/core/src/sites.rs` | 全仓 Rust 侧平台域名、展示名、防盗链 Referer 与视频平台识别 | `crates/core/src/sites.rs` | `AGENTS.md` |
| `crates/core/src/config/` | `Edition`、`AppSettings`、配置/引擎目录、阅读排版常量与边界 | `crates/core/src/config/{edition,settings,paths,typography}.rs` | `AGENTS.md` |
| `crates/bridge/src/` | 127.0.0.1 HTTP 桥、配对鉴权、v4 协议、载荷限额 | `crates/bridge/src/lib.rs`、`video.rs` | `extension/README.md` |
| `crates/cli/src/` | 无头 CLI 读写与导出、内嵌 AI 技能指引 | `crates/cli/src/commands.rs` | `docs/AGENT_INSTALL.md` |
| `crates/app/src/platform/` | 跨端底层隔离：能力快照、子进程、系统壳层与三端原生 WebView | `platform/{caps,process,shell}.rs`、`platform/webview/*.rs` | `AGENTS.md` |
| `crates/app/src/bg/` | 后台任务队列、异步 Backend 调度、Quiet 双向同步 | `bg/{protocol,library_ops,desktop_ops,video_ops}.rs`、`bg/quiet_sync/` | `docs/CORE-API.md` |
| `crates/app/src/app/`、`state/` | 主窗口协调、分域状态及切库重置 | `app/*.rs`、`state/*.rs`、`lib.rs` | `AGENTS.md` |
| `crates/app/src/`（非 UI） | 主题、动效、图片缓存、原生毛玻璃、更新与配置适配 | `palette.rs`、`motion.rs`、`image_cache.rs`、`update/` | [设计系统](design/DESIGN_SYSTEM.md) |
| `crates/app/src/ui/` | 三栏工作区、阅读器、设置、图库与弹层 | `ui/{reader,content,settings,inspector,overlay,quiet_gallery,quiet_modal}/` | [设计系统](design/DESIGN_SYSTEM.md) |
| `crates/app/src/ui/shared/` | 共用工具组、弹窗遮罩、容器与拖拽浮影 | `pill.rs`、`modal_shell.rs`、`drag_ghost.rs` | [共享组件](design/COMPONENTS.md) |
| `crates/app/tests/` | 集成测试与保留私有访问的外置单元测试 | `crates/app/tests/*.rs`、`tests/unit/*.rs` | `CONTRIBUTING.md` |
| `crates/web/` | Wasm 网页演示入口（复用 `fullfold-app` 与官方 GPUI web 平台） | `crates/web/src/lib.rs`、`crates/app/src/web*.rs` | `CONTRIBUTING.md` |
| `extension/` | MV3 浏览器扩展：12 站点适配器、活 DOM 提取、离线快照、视频登记、离线队列 | `extension/public/manifest.json`、`src/lib/sites/registry.ts`、`payload.ts` | `extension/README.md` |
| `skills/fullfold/` | AI 代理技能定义与更新检查脚本 | `skills/fullfold/SKILL.md`、`version.json` | `docs/AGENT_INSTALL.md` |
| `release/`、`packaging/` | 版本资产登记表、Windows Inno Setup 安装脚本 | `release/version-assets.json`、`packaging/windows/fullfold.iss` | `docs/RELEASE-ASSETS.md` |
| `scripts/`、`tools/perf/` | 卫生与棘轮、载荷/桥接契约、版本/许可门禁、双端打包、真窗口冒烟、万级基准 | `scripts/{hygiene,payload_limits,check}.py`、`hygiene_ratchet.json` | `CONTRIBUTING.md`、`docs/PERFORMANCE-BENCH.md` |
| `scripts/layers.py`、`layers_ratchet.json` | 秒级分层依赖门禁与 `ui/` 历史例外基线（只降不涨） | `scripts/layers.py` | `CONTRIBUTING.md`、本文 |
| `scripts/release_features.py`、`release_verify.py` | 发版特性白名单（禁 `gpui-driver`/`devtools`/`--all-features`，强制 `--locked`）与成品自检（端点/文案/资产/SHA256SUMS） | 同名脚本 | `docs/RELEASE.md` |
| `scripts/shared_mock.py`、`shared-mock/` | 100% 合成中英文轻样本库（校验/重建/物化），供无焦点巡检、老库回环与官网试玩 | `shared-mock/.fullfold/library.json`、`scripts/shared_mock.py` | `shared-mock/README.md` |
| `tools/harness/` | 无焦点 GUI 自动化测试脚手架（Phase 1：`gpui-driver` 剧本解析、隔离库复制、stdin 驱动与报告）；未传 `--library` 时默认自动复制 `shared-mock/` 到临时隔离工作区 | `tools/harness/run.py`、`scenarios/smoke.txt` | `tools/harness/README.md` |
| `website/` | 官网下载页与 Wasm 演示托管（下载直链纳入版本资产检查） | `website/index.html` | `docs/RELEASE-ASSETS.md` |

## 4. 跨端不变量与防漂移门禁

| 不变量 | 校验脚本 | 触发时机 |
|---|---|---|
| 隐私/密钥/禁入目录/GPUI 圆角/结构防膨胀棘轮（R1–R5）/`AGENTS.md`==`CLAUDE.md` | `scripts/hygiene.py` + `scripts/hygiene_ratchet.json` | 每次改动按需 / pre-commit / 发版 |
| 桥 / 核心库 / 扩展 / 假桥 9 组限额 + 正式/开发端口段 + 协议版本一致 | `scripts/payload_limits.py` | 改桥/捕获/扩展载荷时 & 发版 |
| 5 个工作区包、安装器、双份 README、官网直链、内置亮点版本一致 | `scripts/version_assets.py --check` | 升版 & 发版 |
| 扩展独立版本与双版本隔离：manifest / package / package-lock 与已发布基线一致，开发构建（`build:dev`）写入开发名称、图标、固定开发公钥与 `version_name`（含产物内容短指纹），正式构建（`build:release`）去除全部开发标记，禁止跳号；`dist-dev` / `dist-release` 快照不入库 | `scripts/extension_version.py` + `scripts/hygiene.py` | 改扩展 & 发版 |
| `THIRD_PARTY.md` 与 `Cargo.lock` / `package-lock.json` 一致 | `scripts/licences.py --check` | 改依赖 & 发版 |
| 分层依赖方向与 `ui/` 不绕开 `Backend`/`bg`，历史例外只降不涨 | `scripts/layers.py` + `scripts/layers_ratchet.json` | 每次提交 & 发版（全部三档 `check.py`） |
| 云同步协议常量/规范 JSON/跨语言向量与服务端契约一致 | `crates/core/tests/sync_vectors.rs`、`crates/core/tests/sync_deploy.rs`、`services/cloud-sync-worker`（`node --test`） | 改 `sync/protocol.rs`、`shared/protocol.json`、`shared/vectors.json` 或 Worker 时 |
| 发版只启用生产默认特性（`default=[]`，禁 `gpui-driver`/`devtools`/`--all-features`，全部 `--locked`） | `scripts/release_features.py` | `check.py` 全部三档、`release.yml`、CI |
| 最终二进制包含关键线上地址、发版说明非空含 tag、资产命名/数量与 `SHA256SUMS.txt` 一致 | `scripts/release_verify.py` | 打包脚本、`release_merge.py`、`release_publish.py`、`check.py --full` |
| 合成轻样本库结构/哈希/体积与中英文覆盖合法 | `scripts/shared_mock.py --check` | `check.py` 全部三档、CI |

### 扩展离线队列、桥接请求号与界面回执

- 桥 `POST /v1/capture` 支持稳定请求号 `X-Fullfold-Capture-Id`（8–96 字符 `[A-Za-z0-9_-]`）；同一 `library:requestId` 的并发/重试共享同一任务结果，浏览器超时重试不会重复写库；失败任务不留在幂等缓存中，同请求号重试会重新执行，成功结果继续去重。视频登记接口只在后端落盘成功后返回 202，失败返回非 2xx 让扩展保留重试凭据；App 侧视频秒存任务携带所属图库身份，切库后的旧请求被拒绝且不写新库。
- 扩展离线队列超过内联阈值的大载荷存 IndexedDB（`fullfold-offline-payloads`），完整保留 `data_base64`/截图字节绝不剥离；storage 或 IndexedDB 读取失败返回显式加载失败（`loadOfflineQueueState`），所有修改/补存/完成操作 fail-closed，不用截断队列覆盖原存储或清理未引用载荷，恢复后可重新加载完整队列。存储写失败明确报错不谎报已暂存；完成/失败移出队列与追加失败记录在同一次 `chrome.storage.local.set` 原子提交，失败记录保留可恢复载荷。token 清除按 `expectedToken` 只删发出旧请求时的那枚，迟到 401 不清新配对 token。
- 界面回执与规则：移入回收站/恢复仅在真实逐项回包后更新撤销栈和提示；重抓确认/回包绑定库身份、请求号与条目版本；对照窗资源失败明确显示 `Missing` 而非永久 Loading；共享 tooltip 使用真实锚点与 GPUI 实测文字宽度并做视口限宽/换行/翻侧；批注 hover 只在目标变化时换计时器。

## 5. 检查与文档路由

- 三档检查入口 `scripts/check.py`：`--dev`（日常几十秒快检：轻检查 + 受影响 crate 快检）、默认（推送前：轻检查 + 变更影响面及反向依赖 `--all-targets`）、`--full`（发版前：`cargo test --workspace --locked` + wasm 门禁 + 扩展三步 + 本机 dist 成品自检）；`--fast` 为 `--dev` 兼容别名。
- 文档路由：格式真相源 [FORMAT.md](FORMAT.md)｜发版手册 [RELEASE.md](RELEASE.md)｜核心契约 [CORE-API.md](CORE-API.md)｜设计规范 [design/DESIGN_SYSTEM.md](design/DESIGN_SYSTEM.md)、[design/COMPONENTS.md](design/COMPONENTS.md)、[design/FOCUS_AND_SHORTCUTS.md](design/FOCUS_AND_SHORTCUTS.md)｜构建与门禁 [CONTRIBUTING.md](../CONTRIBUTING.md)｜性能 [PERFORMANCE-BENCH.md](PERFORMANCE-BENCH.md)。
