# Repository Guidelines

Fullfold 是本地优先的「网页剪藏 + 素材图库」桌面应用：Rust/GPUI 应用、核心库、CLI、浏览器扩展与本地桥。
本文件面向在本仓库工作的开发者与自动化代理，只保留代理必须遵守的硬规则与代码约定；
`CLAUDE.md` 与本文件逐字节一致（`scripts/hygiene.py` 强校验）。构建、测试、双端打包与发版等操作细节统一写在 `CONTRIBUTING.md`。

## 仓库结构

| 路径 | 职责 |
|---|---|
| `crates/core/` | 核心库 `fullfold-core`：库目录、`item.json`、SQLite/FTS 索引、缩略图、捕获入库、Quiet 导出。**不得依赖 GPUI 或任何界面代码。** |
| `crates/app/` | 桌面应用 `fullfold-app`（GPUI，二进制 `fullfold`）：启动、窗口、三栏界面、图库/阅读器、设置。 |
| `crates/bridge/` | 本地 HTTP 桥 `fullfold-bridge`：配对、协议、载荷限额；扩展与桌面端唯一通道。 |
| `crates/cli/` | 命令行 `fullfold-cli`：不启动界面即可读写图库，供脚本与 AI 代理使用。 |
| `extension/` | MV3 浏览器扩展：右键存图/整页剪藏、正文提取、离线快照、离线队列。 |
| `skills/fullfold/` | AI 技能包；`references/guide.md` 由 CLI `include_str!` 编入二进制。 |
| `packaging/` | Windows Inno Setup 安装器定义；macOS 打包脚本在 `scripts/`。 |
| `tools/perf/` | 可复现性能基准（合成万级库 + 真实滚动/内存采集，仅 Windows/macOS）。 |
| `docs/` | 面向用户的接口与规范：`CORE-API.md`、`PERFORMANCE-BENCH.md`、`AGENT_INSTALL.md`、`ATTRIBUTION.md`。 |
| `assets/`、`scripts/` | 图标资源、双端打包与卫生/自检脚本（用法见 `CONTRIBUTING.md`）。 |

数据真相源只有图库目录里的 `item.json` 与原始文件；`.fullfold/index.db`、`cache/thumbs/` 均可删除重建。

## 安全与隐私红线（完整清单见 CONTRIBUTING.md §5）

- 禁止硬编码本机路径、个人用户名、API Key、token、私钥与私人协作链接（飞书 / Notion 等）；示例一律用 `alice` / `bob` / `example`。
- 禁止读写用户真实图库与正式设置目录；开发版 `Fullfold Dev` 固定使用独立的 `fullfold-dev` 配置与日志目录。测试、基准与手工验证必须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向隔离目录。
- 任何真实用户数据、截图、日志、证据都不进 git。

## 常用命令（完整流程见 CONTRIBUTING.md）

```sh
cargo test --workspace --locked
cargo build --release --locked -p fullfold-app -p fullfold-cli
python scripts/check.py            # 10 步门禁：卫生/卫生自测/技能脚本/限额/插件版本/版本资产/许可/发版规则/Rust/扩展(含真桥联调)
python scripts/check.py --fast     # cargo check 替代全量测试
```

- 工具链固定 `rust-toolchain.toml` 的 1.100.1；所有 Cargo 命令带 `--locked`，不要随手改 `Cargo.lock`。
- Rust 编译慢：默认复用现有 worktree 与隔离 `target` 顺序做多个需求（增量编译），不为每个需求新开工作树冷编译；并行车道、独立回滚或高风险改动才新开。细则见 `CONTRIBUTING.md` §7.1。
- 平台相关代码必须用 `cfg(target_os = ...)` 收口：Windows WebView2、macOS WKWebView、Linux 安全空桩。
- 新的核心逻辑在 `crates/core/tests/` 补集成测试；界面私有逻辑在模块内 `#[cfg(test)]` 单测。

## 分层与代码约定

- `crates/core` 只处理数据与文件，接口以 `crates/core/src/api.rs` 为准（`docs/CORE-API.md` 只是契约摘要）；界面层只通过 `Backend` trait 调用，临时假后端用 `crates/app/src/fake.rs`。
- `crates/app` 的 UI 状态与布局留在 app 内；跨线程后台任务走 `crates/app/src/bg.rs` 的消息通道，不阻塞 UI 线程。
- 图片一律按显示尺寸取缩略图（256/512/1024）；列表、卡片、灯箱不得直接加载 GIF/WebP 动图原图——GPUI 会一次性解码全部帧。动图走核心生成的静态首帧 JPEG。
- 图片显示使用 `BudgetedImageCache`（按字节 LRU，淘汰时 `drop_image` 释放纹理）；不要恢复无界 `img(path)` 直连。
- GPUI 的 `overflow_hidden()` 不裁圆角：圆角容器内贴边子层不要写冗余 `.bg()`；异底色或铺满的 `img()` 用 `palette::inner_border_radius(outer, border)` 配 `rounded_t/b/l/r`，自定义输入壳加 `.appearance(false)`；漏配会被 `hygiene.py` 拦下。
- 本地桥载荷限额在 `crates/bridge/src/lib.rs`、`crates/core/src/capture.rs`、`extension/src/lib/{payload,bridge}.ts` 与 `extension/test/mock-bridge.mjs` 同步；改一处必须跑 `python scripts/payload_limits.py`（`check.py` 已接入）。
- 离线快照：扩展保留完整文档与样式表；核心 `snapshot::sanitize` 只剔除脚本/事件属性/危险协议，保留 `<head>`、`<style>`、类名与行内样式。不要退回 ammonia 白名单重建整页。
- 日志：启动最早阶段调用 `logging::install()`；Windows 正式版日志在 `%LOCALAPPDATA%\fullfold\logs\fullfold.log`（开发版 `fullfold-dev`），测试用 `FULLFOLD_LOG_DIR` 隔离。

## UI/UX 设计规则

- 涉及界面视觉与交互设计的任务（新页面/新组件、视觉或动效调整、布局与信息层级、UI 评审）必须先加载并使用 `oil-ui-pro` skill 的规则与流程：先分清范围与页面领域，按该 skill 的确认点执行（方向先经用户确认再实现），用真窗口截图验收，并按该 skill 的评审协议组织评审；字体、色彩、间距、圆角与动效取值遵循其领域规则，再落到本仓库 token（`palette.rs` / `metrics.rs` / `motion.rs`）。
- 用户点名的小改动（改文案、删指定元素、复用现有样式调间距等）按用户指示直接做，不因本节触发完整设计流程。
- 每个涉及前端/界面修改的功能完成后，必须产出「前后对比图」：同窗口、同视口、同主题（明/暗分别出）的修改前与修改后截图成对保存，随交付报告给出绝对路径；修复类先以修复前代码建基线再改，新增界面用「改动前无此界面」的旧版截图作前图。
- 例外档：纯文案、纯内部逻辑、无可见变化的修改，交付 1 张关键截图或一句话说明无需对比。

## 开发验收与真实样本 E2E 红线

- 验证分工：开发会话只做功能自测（编译 + 相关单测 + 核心场景）；独立复核按风险另派；全量 `check.py` 只在合并后的最终 main / 发版前跑一次，日常按改动范围验证（§3.1）。
- 涉及网页抓取/快照、阅读器渲染、图库或核心 UI 交互的改动，禁止只以「单测全绿 / 文件落盘」充当验收：必须用真实样本进真窗口 E2E，并审阅截图确认无缺图、错位、遮挡。
- 每个在真机或真实网页上踩到的缺陷修复时，必须把最小复现样本与硬断言沉淀进回归测试。
- 新增或宣称支持的能力（新平台适配等）上线前，至少有一条从真实入口到桌面渲染/播放的完整端到端验证，禁止用模拟单测替代。
- 纯文案、脚本、独立小工具函数跑日常轻量检查即可；前台真窗口冒烟（`scripts/smoke_gui.py`）严禁在用户使用桌面时循环弹窗。

## 性能与存储敏感（开发必读）

- Fullfold 是本地优先的常驻桌面应用，对**性能、内存、磁盘与网络流量敏感**；任何功能实现都需要默认考虑这些成本，而不是上线后补救。
- 新增功能默认不做常驻轮询、后台全库扫描或自动联网；批量/循环任务必须限速、可取消、可恢复，大任务走后台线程不阻塞 UI。
- 磁盘只增可控：缓存必须可删可重建；版本/历史/衍生文件要有上限（条数或体积）且在交付中说明；不得自动增长而用户无感知。
- 涉及图库、缩略图、图片缓存、滚动路径或启动流程的改动，必须按下方性能基准复跑并对比峰值。
- 引入新依赖、大缓存或显著存储增长时，交付中主动申报取舍与实测数字（启动耗时、帧耗、内存、体积），不得默默接受劣化。

## 性能基准

```sh
python tools/perf/run.py --mode smoke   # 1,000 条快速验证，约 1 分钟
python tools/perf/run.py --mode full    # 10,000 条完整基准，约 4 分钟
```

- 基准会构建 release、使用隔离配置与合成库；结果写到系统临时目录 `fullfold-evidence/perf-bench/`（仓库外），可用 `--out` 或 `FULLFOLD_PERF_OUT` 覆盖。
- 仅支持 Windows / macOS；改图库、缩略图、图片缓存或滚动路径后应复跑并对比峰值，口径见 `docs/PERFORMANCE-BENCH.md`。

## 提交与发版

- 提交信息用简短祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` / `chore:` 前缀；一次提交只做一件事。
- 提交前核对 `git status`：不包含日志、临时库、截图、基准结果、`node_modules`、`dist/`；不提交 `target/`、`.fullfold/`。
- 双设备协同、风险分层（T0/T1/T2）与发版总闸以 `CONTRIBUTING.md` §8 与 `scripts/release_checklist.py` 输出为准。
- 发版前跑 `python scripts/check.py` 与 `python scripts/hygiene.py --tag v<版本>`；修改 `AGENTS.md` 必须同步 `CLAUDE.md`。

## 文档地图

按需读，不必通读：

- 开工前：本文件 + `CONTRIBUTING.md` §3.1（日常验证只按改动范围）
- 环境、构建、测试、双端打包、sccache 与发版：`CONTRIBUTING.md`
- 界面视觉与组件：`docs/design/DESIGN_SYSTEM.md`、`docs/design/COMPONENTS.md`
- 核心契约：`docs/CORE-API.md` 与 `crates/core/src/api.rs`
- 性能基线与证据口径：`docs/PERFORMANCE-BENCH.md`
- 发版资产（仓库外）：`docs/RELEASE-ASSETS.md`
- 开发排障与验证技巧：`docs/QA-NOTES.md`
- 第三方组件与字体许可：`THIRD_PARTY.md`（由 `python scripts/licences.py` 生成）
- 素材与参考说明：`docs/ATTRIBUTION.md`
