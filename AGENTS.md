# Repository Guidelines

Fullfold（代码名 tuxia）是本地优先的「网页剪藏 + 素材图库」桌面应用：Rust/GPUI 应用、核心库、浏览器扩展与本地桥。本文件面向在本仓库工作的开发者与自动化代理；`CLAUDE.md` 与本文件保持一致，修改其一必须同步另一份。

## 仓库结构

| 路径 | 职责 |
|---|---|
| `crates/core/` | 核心库 `fullfold-core`：库目录、`item.json`、SQLite/FTS 索引、缩略图、捕获入库、Quiet 导出。**不得依赖 GPUI 或任何界面代码。** |
| `crates/app/` | 桌面应用 `fullfold-app`（GPUI，二进制 `fullfold`）：启动、窗口、三栏界面、图库/阅读器、设置。 |
| `crates/bridge/` | 本地 HTTP 桥 `fullfold-bridge`：配对、协议解析、载荷限额；扩展与桌面端的唯一通道。 |
| `extension/` | MV3 浏览器扩展：右键存图/整页剪藏、正文提取、高保真离线快照、离线队列。 |
| `tools/perf/` | 可复现性能基准（合成万级库 + 真实滚动/内存采集）。 |
| `docs/` | 契约与接口：`CORE-API.md`、`CONTRACT-v*.md`、`PERFORMANCE-BENCH.md`、`UI-SPEC*.md`。 |
| `assets/`、`scripts/` | 图标资源与打包/发布脚本。 |

数据真相源只有图库目录里的 `item.json` 与原始文件；`.fullfold/index.db`、`cache/thumbs/` 均可删除重建。

## 构建与测试

```sh
cargo test --workspace --locked
cargo build --release --locked -p fullfold-app
cargo check -p fullfold-app --locked
```

- 工具链固定为 `rust-toolchain.toml` 的 1.100.1；提交前保证 `--locked` 可用，不要随手改 `Cargo.lock`。
- Windows 下建议设 `TEMP=C:\temp`、`TMP=C:\temp` 再跑测试（长路径与临时库隔离）。
- 浏览器扩展：
  ```sh
  cd extension
  npm ci            # 首次或 node_modules 缺失时
  npm test          # vitest（jsdom 环境）
  npm run build     # tsc --noEmit + 两次 vite 打包
  ```
- 新的核心逻辑（几何/索引/捕获/快照）在 `crates/core/tests/` 补集成测试；界面私有逻辑在模块内 `#[cfg(test)]` 单测。

## 性能基准

```sh
python tools/perf/run.py --mode smoke   # 1,000 条快速验证，约 1 分钟
python tools/perf/run.py --mode full    # 10,000 条完整基准，约 4 分钟
```

- 基准会构建 release、生成合成库并驱动真实前台窗口滚动；结果默认写到仓库外的 `C:/temp/fullfold-evidence/`。
- 基准通过 `FULLFOLD_DEMO_LIB` 打开合成库，并把 `APPDATA` / `LOCALAPPDATA` 指向隔离目录；**禁止**让它读写用户正式库或 `%APPDATA%\fullfold`、`%APPDATA%\tuxia` 设置。
- 图片内存/显存指标看 `docs/PERFORMANCE-BENCH.md`；改动图库、缩略图、图片缓存或滚动路径后应复跑并对比峰值。

## 分层与代码约定

- `crates/core` 只处理数据与文件，接口以 `docs/CORE-API.md` 为准；界面层只通过 `Backend` trait 调用。需要“临时假后端”时用 `crates/app/src/fake.rs`。
- `crates/app` 的 UI 状态与布局留在 app 内；跨线程后台任务走 `crates/app/src/bg.rs` 的消息通道，不阻塞 UI 线程。
- 图片一律按显示尺寸取缩略图（256/512/1024）；**列表、卡片、灯箱不得直接加载 GIF/WebP 动图原图**——GPUI 会一次性解码全部帧，数百帧就是数百 MB。动图走核心生成的静态首帧 JPEG。
- 图片显示使用 `BudgetedImageCache`（按字节 LRU，会在淘汰时 `drop_image` 释放纹理）；不要恢复 GPUI 全局资产缓存的无界 `img(path)` 直连。
- 本地桥的载荷限额在 `crates/bridge/src/lib.rs` 与 `crates/core/src/capture.rs`、`extension/src/lib/payload.ts` 三处同步；改一处必须同时改另外两处并补测试。
- 离线快照：扩展负责保留完整文档与样式表；核心 `snapshot::sanitize` 只剔除脚本/事件属性/危险协议，保留 `<head>`、`<style>`、类名与行内样式。不要退回 ammonia 白名单重建整页。
- 日志：应用启动最早阶段调用 `logging::install()`；Windows 日志在 `%LOCALAPPDATA%\fullfold\logs\fullfold.log`，panic 会先落盘再交给默认钩子。测试用 `FULLFOLD_LOG_DIR` 隔离。
- 不要在用户目录写测试数据；基准与手工验证都在 `C:\temp\fullfold-evidence\` 等仓库外目录进行，证据不入 git。

## 提交与验收

- 提交信息用简短的祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` 前缀；一次提交只做一件事。
- 提交前核对 `git status`：不要包含日志、临时库、截图、基准结果或 `node_modules`。
- 行为改变需附：跑过的测试命令、基准前后对比（内存/帧耗时）、必要的截图或产物路径（仓库外）。
- 不提交 `target/`、`.fullfold/`、`opti_result_*` 类生成物；不要改动用户设置文件来“让测试通过”。

## 参考

- 性能基线与证据口径：`docs/PERFORMANCE-BENCH.md`
- 核心接口冻结：`docs/CORE-API.md`
- 剪藏/扩展协议：`docs/CONTRACT-v5.md`（及历史版本）
