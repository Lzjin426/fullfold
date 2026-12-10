# Repository Guidelines

Fullfold 是本地优先的「网页剪藏 + 素材图库」桌面应用：Rust/GPUI 应用、核心库、浏览器扩展与本地桥。
本文件面向在本仓库工作的开发者与自动化代理；`CLAUDE.md` 与本文件逐字节一致，修改其一必须同步另一份。

## 仓库结构

| 路径 | 职责 |
|---|---|
| `crates/core/` | 核心库 `fullfold-core`：库目录、`item.json`、SQLite/FTS 索引、缩略图、捕获入库、Quiet 导出。**不得依赖 GPUI 或任何界面代码。** |
| `crates/app/` | 桌面应用 `fullfold-app`（GPUI，二进制 `fullfold`）：启动、窗口、三栏界面、图库/阅读器、设置。 |
| `crates/bridge/` | 本地 HTTP 桥 `fullfold-bridge`：配对、协议解析、载荷限额；扩展与桌面端的唯一通道。 |
| `extension/` | MV3 浏览器扩展：右键存图/整页剪藏、正文提取、高保真离线快照、离线队列。 |
| `tools/perf/` | 可复现性能基准（合成万级库 + 真实滚动/内存采集）。 |
| `docs/` | 面向用户的接口与规范：`CORE-API.md`、`PERFORMANCE-BENCH.md`、`UI-SPEC*.md`、`AGENT_INSTALL.md`、`ATTRIBUTION.md`。 |
| `assets/`、`scripts/` | 图标资源、打包发布脚本与仓库卫生/自检脚本。 |

数据真相源只有图库目录里的 `item.json` 与原始文件；`.fullfold/index.db`、`cache/thumbs/` 均可删除重建。

## 公开仓库与私有文件的边界

- **属于公开仓库**：源码、`crates/`、`extension/`、`skills/`、面向用户的 `docs/`、`assets/`、构建与自检脚本。
- **绝不入库**：内部评审/验收记录、契约草稿（`CONTRACT-*`、`PLAN-*`）、竞品参考素材、本机截图与基准证据、个人笔记与临时库。
  这类内容放在仓库外的本地目录；需要留档时由维护者自行备份。
- `reports/`、`docs/reference/` 已同时写入 `.gitignore` 与卫生门禁，误加会被 CI 拦下。

## 安全与隐私红线

- 禁止硬编码本机路径（个人临时目录等）、个人用户名、API Key、token、私钥与私人协作链接（飞书 / Notion 等）。
- 测试与示例一律用匿名占位（`alice`、`bob`、`example`）；临时目录用 `std::env::temp_dir()` 或系统通用目录，不要写死盘符。
- 禁止读写用户真实图库与正式设置目录（`%APPDATA%\fullfold`、`~/Library/Application Support/fullfold`、`~/.config/fullfold`）。
  开发版（`Fullfold Dev`）固定使用独立的 `fullfold-dev` 配置与日志目录，绝不读写正式版的设置、`last`/`recent` 或真实图库；正式版路径保持不变。
  测试、基准与手工验证必须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向隔离目录。
- 任何真实用户数据、截图、日志、证据都不进 git。

## 构建与测试

```sh
cargo test --workspace --locked
cargo build --release --locked -p fullfold-app
cargo check -p fullfold-app --locked
```

- 工具链固定为 `rust-toolchain.toml` 的 1.100.1；提交前保证 `--locked` 可用，不要随手改 `Cargo.lock`。
- 平台相关代码必须用 `cfg(target_os = ...)` 收口，保证三端都能编译：Windows 用 WebView2，macOS 用 WKWebView，Linux 走安全空桩。
- Windows 下若 `%TEMP%` 含空格，可把 `TEMP` / `TMP` 指到无空格目录再跑测试；`scripts/check.py` 会自动处理并在报告里注明。
- 浏览器扩展：
  ```sh
  cd extension
  npm ci            # 首次或 node_modules 缺失时
  npm test          # vitest（jsdom 环境）
  npm run build     # tsc --noEmit + 两次 vite 打包
  ```
- 新的核心逻辑（几何/索引/捕获/快照）在 `crates/core/tests/` 补集成测试；界面私有逻辑在模块内 `#[cfg(test)]` 单测。

## 多 worktree 编译提速（sccache）

- 推荐本机安装 sccache（系统包管理器或 `cargo install sccache --locked`），并在 `~/.cargo/config.toml` 配置：

  ```toml
  [build]
  rustc-wrapper = "sccache"   # 也可写 sccache 的绝对路径
  ```

- 所有 worktree 与分支共用同一份 Rust 编译缓存，并行构建零锁冲突，新 worktree 不再反复冷编，也不用为此改 `CARGO_TARGET_DIR`。

## 提交前自检

```sh
python scripts/hygiene.py        # 本机路径 / 密钥 / 禁入文件 / 文档同步 / 版本号
python scripts/check.py          # 卫生 + 许可 + Rust 全量测试 + 扩展测试与构建
python scripts/check.py --fast   # 只做卫生 + 许可 + cargo check + 扩展
```

- 推荐启用 opt-in 钩子（秒级拦截）：`git config core.hooksPath scripts/hooks`。
- 自动生成物不要手改：`THIRD_PARTY.md` 由 `python scripts/licences.py` 生成，改依赖后重新生成并一起提交。

## 性能基准

```sh
python tools/perf/run.py --mode smoke   # 1,000 条快速验证，约 1 分钟
python tools/perf/run.py --mode full    # 10,000 条完整基准，约 4 分钟
```

- 基准会构建 release、生成合成库并驱动真实前台窗口滚动；结果默认写到系统临时目录下的 `fullfold-evidence/perf-bench/`（仓库外），可用 `--out` 或 `FULLFOLD_PERF_OUT` 覆盖。
- 基准通过 `FULLFOLD_DEMO_LIB` 打开合成库，并把 `APPDATA` / `LOCALAPPDATA` 指向隔离目录；**禁止**让它读写用户正式库或 `%APPDATA%\fullfold` 设置。
- 图片内存/显存指标看 `docs/PERFORMANCE-BENCH.md`；改动图库、缩略图、图片缓存或滚动路径后应复跑并对比峰值。

## 分层与代码约定

- `crates/core` 只处理数据与文件，接口以 `docs/CORE-API.md` 为准；界面层只通过 `Backend` trait 调用。需要“临时假后端”时用 `crates/app/src/fake.rs`。
- `crates/app` 的 UI 状态与布局留在 app 内；跨线程后台任务走 `crates/app/src/bg.rs` 的消息通道，不阻塞 UI 线程。
- 图片一律按显示尺寸取缩略图（256/512/1024）；**列表、卡片、灯箱不得直接加载 GIF/WebP 动图原图**——GPUI 会一次性解码全部帧，数百帧就是数百 MB。动图走核心生成的静态首帧 JPEG。
- 图片显示使用 `BudgetedImageCache`（按字节 LRU，会在淘汰时 `drop_image` 释放纹理）；不要恢复 GPUI 全局资产缓存的无界 `img(path)` 直连。
- GPUI 的 `overflow_hidden()` 只按矩形裁剪，不裁圆角：圆角容器内贴边子层不要写冗余 `.bg()`；异底色或铺满的 `img()` 用 `palette::inner_border_radius(outer, border)` 配 `rounded_t/b/l/r`，自定义输入壳加 `.appearance(false)`；漏配会被 `scripts/hygiene.py` 拦下。
- 本地桥的载荷限额在 `crates/bridge/src/lib.rs`、`crates/core/src/capture.rs`、`extension/src/lib/payload.ts` 三处同步，测试假桥 `extension/test/mock-bridge.mjs` 也镜像同一组值；改一处必须同步全部并跑 `python scripts/payload_limits.py`（`check.py` 已接入，漏改即报红）。
- 离线快照：扩展负责保留完整文档与样式表；核心 `snapshot::sanitize` 只剔除脚本/事件属性/危险协议，保留 `<head>`、`<style>`、类名与行内样式。不要退回 ammonia 白名单重建整页。
- 日志：应用启动最早阶段调用 `logging::install()`；Windows 正式版日志在 `%LOCALAPPDATA%\fullfold\logs\fullfold.log`（开发版为 `%LOCALAPPDATA%\fullfold-dev\logs\fullfold.log`），panic 会先落盘再交给默认钩子。测试用 `FULLFOLD_LOG_DIR` 隔离。
- 不要在用户目录写测试数据；基准与手工验证都在系统临时目录下的 `fullfold-evidence/` 等仓库外目录进行，证据不入 git。

## 双设备协同与发版门禁

两台电脑分工发版：设备 A 开发自测，设备 B 在另一台机器补测平台差异，云端三端 CI 兜底。
**验收记录只写在 GitHub 发版检查单 Issue 里，不提交进 git。**

- **设备 A（准备发版）**：跑 `python scripts/check.py`；用 `python scripts/release_checklist.py --version v<版本>` 生成清单并粘进 Issue；勾掉已测项、写清未覆盖项，再交棒。
- **设备 B（接棒）**：先读检查单，或跑 `python scripts/release_checklist.py --platform <windows|macos|linux>` 只取本平台必测项；改过 `extension/**` 或本地桥，先 `cd extension && npm ci && npm run build` 并提醒维护者刷新扩展；一律用隔离库与隔离配置目录，测完回勾 Issue。
- **风险分层**：T0（文档 / CI / 测试）云端 CI 全绿即可；T1（通用源码）本平台 2 分钟快检；T2（平台原生高危）双端真机逐条签收。等级与必测项以脚本输出为准。
- **发版总闸**：云端三端 CI 未全绿、Issue 双端必测项未全部勾选、`hygiene.py --tag` 或 `check.py` 未过、维护者未明确同意，一律不得打 tag 发版。

## 开发验收与真实样本 E2E 红线

- 涉及网页抓取/快照、阅读器渲染、图库、视频或核心 UI 交互的改动，禁止只以「单测全绿 / 文件落盘」充当验收：必须用真实样本进真窗口 E2E，并审阅产出的截图，确认无缺图、错位、遮挡后才交付。
- 每个在真机或真实网页上踩到的缺陷（缺图、标题层级丢失、快照浮层遮挡、切条目跳动、视频播放等），修复时必须把最小复现样本和硬断言沉淀进回归测试。
- 新增或宣称支持的能力（视频、新平台适配等）上线前，至少有一条从真实入口到桌面渲染/播放的完整端到端链路验证，禁止用模拟单测替代。
- 轻重边界：纯文案、脚本、独立小工具函数跑日常轻量检查即可，不重复跑全套门禁；前台真窗口冒烟（`scripts/smoke_gui.py`）严禁在用户使用桌面时循环反复弹窗调试。

## 提交与验收

- 提交信息用简短的祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` 前缀；一次提交只做一件事。
- 提交前核对 `git status`：不要包含日志、临时库、截图、基准结果或 `node_modules`。
- 行为改变需附：跑过的测试命令、基准前后对比（内存/帧耗时）、必要的截图或产物路径（仓库外）。
- 不提交 `target/`、`.fullfold/`、`opti_result_*` 类生成物；不要改动用户设置文件来“让测试通过”。
- 三端发版前按 `CONTRIBUTING.md` 的检查清单过一遍；`release.yml` 要求卫生检查与三端构建全部成功才允许发布。

## 参考

- 参与开发、自检与发版：`CONTRIBUTING.md`
- 第三方组件与字体许可：`THIRD_PARTY.md`（由 `python scripts/licences.py` 生成）
- 性能基线与证据口径：`docs/PERFORMANCE-BENCH.md`
- 核心接口冻结：`docs/CORE-API.md`
- 素材与参考说明：`docs/ATTRIBUTION.md`
