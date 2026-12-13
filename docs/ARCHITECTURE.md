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
| fullfold-app      |   UI / Reader / WebView / platform/       | crates/core/       |
| (GPUI Desktop)    |                                           | fullfold-core      |
+---------+---------+                                           | item.json / FTS5   |
          | 复用 UI + 内存演示库                                 | thumbs / Quiet导出 |
          v                                                     +---------+----------+
+-------------------+                                                     ^
| crates/web/       |                                                     | 直接调用
| fullfold-web      |                                           +---------+----------+
| (wasm32 demo)     |                                           | crates/cli/        |
+-------------------+                                           | fullfold-cli       |
                                                                +--------------------+
```

硬分层约束：`crates/core/` 是纯数据与文件引擎，严禁依赖 GPUI 或任何平台 UI；桌面端通过 `Backend` trait 解耦核心库，`crates/web/` 通过同一 `Backend` 接入内存演示后端（`web_demo.rs`）。

## 2. 核心数据流

1. **图库与剪藏持久化（单一真相源）**
   - 磁盘真相源只有图库目录 `YYYY/YYYY-MM/<id>/item.json` 与 `files/` 原始文件；`.fullfold/index.db`（SQLite + FTS5，兼容旧 `.tuxia/`）与 `cache/thumbs/` 均属可删重建派生层。
   - UI 操作发出 `bg::Job` → `bg/mod.rs` 后台线程执行 `Backend` → 通过 `Msg` 与容量 1 唤醒通道回推 UI，绝不阻塞主线程。
2. **浏览器捕获链路（扩展 ↔ 本地桥 ↔ 核心库）**
   - 扩展按 `extension/src/lib/sites/registry.ts` 匹配 12 个站点适配器（未命中回退 Defuddle 活 DOM 提取），在浏览器上下文内直拉防盗链图片并经 `payload.ts` 预检限额。
   - 经 `127.0.0.1` 探测正式版 `47800–47809`（回退开发版 `47810–47819`），`crates/bridge/` 鉴权验限额后交 `crates/core/src/capture.rs` 去重落盘；视频秒存仅传封面与元数据（<16KB），由桌面端按需调用 `yt-dlp`/`ffmpeg` 下载。
3. **阅读器、离线快照与大图渲染**
   - 正文 Markdown 走 `ui/reader_pane.rs` + `ui/reader_blocks.rs`；离线快照经 `core/src/snapshot.rs` 去脚本保样式，桌面端由 `snapshot_webview.rs` 以自定义协议 `fullfold://localhost/` 挂载到 Windows WebView2 / macOS WKWebView（Linux 安全空桩）。
   - 图片按显示档位取缩略图（256/512/1024）并经 `image_cache.rs`（`BudgetedImageCache` 按字节 LRU 淘汰释放纹理）；动图统一走静态首帧 JPEG。
4. **Quiet.md 双向集成**
   - `bg/quiet_sync.rs` + `quiet_cli.rs`（经 `platform::process::run_capture` 调用本机 `quiet` CLI）完成 DocxXML 四色原位高亮导出、批注锚定回推与版本快照扫描；`core/src/quiet_gallery.rs` 提供 Quiet 仓库只读图片索引。
5. **跨平台隔离与自动更新**
   - 子进程（Windows 自动 `CREATE_NO_WINDOW`）与系统壳层（`reveal_in_file_manager` / `open_url` 协议校验 / `open_path`）统一收口 `crates/app/src/platform/`。
   - `update.rs` / `update_install.rs` 负责版本探测、校验下载与平台安装；开发版（`edition.rs`：`Fullfold Dev`）彻底隔离 `fullfold-dev` 配置/日志/端口并关闭自动更新。

## 3. Module Map

| 目录 / 模块 | 职责 | 唯一真相源源码 | 按需专题文档 |
|---|---|---|---|
| `crates/core/src/` | 数据模型、库目录、SQLite/FTS5、缩略图、捕获、快照清洗、Quiet 导出/图库、视频管线 | `crates/core/src/api.rs`、`capture.rs`、`index.rs`、`snapshot.rs` | `docs/CORE-API.md` |
| `crates/bridge/src/` | 127.0.0.1 HTTP 桥、配对鉴权、v4 协议、载荷限额 | `crates/bridge/src/lib.rs` | `extension/README.md` |
| `crates/cli/src/` | 无头 CLI 读写与导出、内嵌 AI 技能指引 | `crates/cli/src/commands.rs` | `docs/AGENT_INSTALL.md` |
| `crates/app/src/platform/` | 跨端底层隔离：子进程封装、URL 校验、系统打开/定位 | `crates/app/src/platform/{process,shell}.rs` | `AGENTS.md` |
| `crates/app/src/bg/` | 后台任务队列、异步 Backend 调度、Quiet 双向同步 | `crates/app/src/bg/{mod,quiet_sync}.rs` | `docs/CORE-API.md` |
| `crates/app/src/`（非 UI） | 应用入口与状态、主题色板、动效、图片缓存、原生毛玻璃、内嵌快照宿主、更新与配置 | `lib.rs`、`palette.rs`、`image_cache.rs`、`snapshot_webview.rs`、`settings.rs`、`edition.rs` | `docs/design/DESIGN_SYSTEM.md` |
| `crates/app/src/ui/` | 三栏工作区（侧栏/工具栏/图库与剪藏流/阅读器/检查器）、共享原语、弹层与模态框 | `ui/{widgets,metrics,menu,dialog}.rs`、`ui/reader_pane.rs`、`ui/content.rs` | `docs/design/DESIGN_SYSTEM.md` |
| `crates/app/tests/` | 独立集成测试（Quiet 同步、WebView 状态机、Quiet CLI E2E） | `crates/app/tests/*.rs` | `CONTRIBUTING.md` |
| `crates/web/` | Wasm 网页演示入口（复用 `fullfold-app` + `patches/gpui-pre-web`） | `crates/web/src/lib.rs`、`crates/app/src/web*.rs` | `CONTRIBUTING.md` |
| `extension/` | MV3 浏览器扩展：12 站点适配器、活 DOM 提取、离线快照、视频登记、离线队列 | `extension/public/manifest.json`、`src/lib/sites/registry.ts`、`src/lib/payload.ts` | `extension/README.md` |
| `skills/fullfold/` | AI 代理技能定义与更新检查脚本 | `skills/fullfold/SKILL.md`、`version.json` | `docs/AGENT_INSTALL.md` |
| `release/`、`packaging/` | 版本资产登记表、Windows Inno Setup 安装脚本 | `release/version-assets.json`、`packaging/windows/fullfold.iss` | `docs/RELEASE-ASSETS.md` |
| `scripts/`、`tools/perf/` | 卫生与防膨胀棘轮、限额/版本/许可门禁、双端打包、真窗口冒烟、万级性能基准 | `scripts/hygiene.py`、`scripts/hygiene_ratchet.json`、`scripts/check.py` | `CONTRIBUTING.md`、`docs/PERFORMANCE-BENCH.md` |
| `website/` | 官网下载页与 Wasm 演示托管（下载直链纳入版本资产检查） | `website/index.html` | `docs/RELEASE-ASSETS.md` |

## 4. 跨端不变量与防漂移门禁

| 不变量 | 校验脚本 | 触发时机 |
|---|---|---|
| 隐私/密钥/禁入目录/GPUI 圆角/结构防膨胀棘轮（R1–R5）/`AGENTS.md`==`CLAUDE.md` | `scripts/hygiene.py` + `scripts/hygiene_ratchet.json` | 每次改动按需 / pre-commit / 发版 |
| 桥 / 核心库 / 扩展 / 假桥 5 组载荷限额一致 | `scripts/payload_limits.py` | 改桥/捕获/扩展载荷时 & 发版 |
| 5 个工作区包、安装器、双份 README、官网直链、内置亮点版本一致 | `scripts/version_assets.py --check` | 升版 & 发版 |
| 扩展 `manifest.json` 与 `package.json` 版本一致 | `scripts/extension_version.py` | 改扩展 & 发版 |
| `THIRD_PARTY.md` 与 `Cargo.lock` / `package-lock.json` 一致 | `scripts/licences.py --check` | 改依赖 & 发版 |
