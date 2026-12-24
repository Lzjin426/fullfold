# Repository Guidelines

Fullfold 是本地优先的「网页剪藏 + 素材图库」跨平台应用（Rust/GPUI 桌面端、核心库、本地桥、CLI、Wasm 演示与 MV3 浏览器扩展）。
`CLAUDE.md` 必须与本文件逐字节一致（`scripts/hygiene.py` 强校验）。

## 模块地图

| 路径 | 职责 |
|---|---|
| `crates/core/` | 核心库 `fullfold-core`：库目录、`item.json`、SQLite/FTS5、缩略图、捕获入库、Quiet 导出。**严禁依赖 GPUI/界面。** |
| `crates/core/src/sync/` | 云同步核心（v0.1.10）：内容寻址协议对象与分块、S3/WebDAV/自部署远端适配、同步引擎与三方合并、冲突/10 秒撤销、版本历史、首次备份、视频开关与 Cloudflare 一键自部署客户端；库外状态与密钥边界见 `docs/FORMAT.md` 第 13 节。**严禁依赖 GPUI/界面，wasm 不编译。** |
| `services/cloud-sync-worker/` | 自部署云同步服务端（Cloudflare Workers + D1 + Durable Objects + 可选 R2，Node 24 零运行时依赖）：`/v1/*` 端点、一次性 setup 与配对、head CAS、对象信封/配额；与客户端共享 `shared/protocol.json` + `shared/vectors.json`。 |
| `crates/app/` | 桌面端 `fullfold-app`（GPUI，`fullfold`）：三栏界面、阅读器/快照、`bg/` 异步执行器、`platform/` 跨端进程与壳层隔离。 |
| `crates/app/src/ui/` | 共享原语见 `shared/{pill,modal_shell,tile_rects}.rs`、`settings/{style,rows}.rs`、`tooltip.rs`，规范见 `docs/design/`。 |
| `crates/bridge/` | 本地 HTTP 桥 `fullfold-bridge`：配对、鉴权、v4 协议与载荷限额；扩展与桌面端唯一通道。 |
| `crates/cli/` | 命令行 `fullfold-cli`：无界面读写图库，供脚本与 AI 代理使用。 |
| `crates/web/` | 网页演示 `fullfold-web`（wasm32）：复用 `fullfold-app` 界面与内存演示库。 |
| `extension/` | MV3 浏览器扩展：12+ 站点活 DOM 提取、反防盗链存图、离线快照、视频登记、离线队列。 |
| `skills/fullfold/` | AI 技能包；`references/guide.md` 由 CLI `include_str!` 编入二进制。 |
| `website/` | 官网落地页与演示承载（含 wasm 演示托管）。 |
| `release/`、`packaging/` | 版本资产登记表 `version-assets.json`；Windows Inno Setup 安装器定义。 |
| `shared-mock/`、`tools/harness/` | 100% 合成中英文轻样本库（`scripts/shared_mock.py` 校验/重建/物化）；无焦点 GUI 自动化测试脚手架（Phase 1，默认自动复制 `shared-mock/` 到临时库）。 |
| `tools/perf/`、`scripts/`、`assets/`、`docs/` | 万级库性能基准、门禁/打包脚本、图标资源、面向用户与架构的活文档。 |

## 六条工程底线

1. **先查后写（Reuse-First）**：动笔前先查 `crates/app/src/ui/{widgets,metrics,menu,dialog}.rs`、`palette.rs`、`crates/core/src/util.rs`、`extension/src/lib/`；可复用或最小扩展绝不另起炉灶，代码复核必查。
2. **单一真相源（No Dual Definition）**：常量、平台域名表、排版/快捷键与配置路径全仓唯一；跨端共享常量必须入防漂移脚本（`payload_limits.py`、`version_assets.py`、`hygiene.py` R5、`layers.py`），由门禁验收。
3. **强制复用共享视觉原语**：按钮、开关、滑块、菜单、弹窗、字号、圆角、阴影与颜色一律取 `palette.rs` 与 `ui/{metrics,widgets,menu,dialog}.rs`，禁止业务页手写私有样式或重复全屏遮罩（`hygiene.py` R5 与 GPUI 圆角门禁拦截）。
4. **单文件体量红线**：`crates/app/src/**/*.rs` 新文件硬上限 ≤ 800 行、内嵌 `#[cfg(test)]` ≤ 200 行；存量超标文件按 `scripts/hygiene_ratchet.json` 只降不涨（`hygiene.py` R1/R4 强拦）。
5. **跨端与跨表面对称契约**：Win/Mac/Linux/Wasm/CLI/扩展共享核心语义；平台差异收口 `crates/app/src/platform/` 与 `cfg(target_os = ...)` 边界，`ui/` 禁新增 `target_os`/`windows`，`app/src/` 禁裸 `Command::new`（`hygiene.py` R2/R3 强拦）。
6. **文档以代码为准**：文档只记稳定契约与不变量，不抄易腐行号、不留过程草稿；文档与代码冲突时以代码为准并顺手修正文档。

## UI 与交互红线

- 视觉看 `docs/design/DESIGN_SYSTEM.md`，组件看 `docs/design/COMPONENTS.md`，焦点与按键看 `docs/design/FOCUS_AND_SHORTCUTS.md`。
- 先复用共享控件。禁止业务页裸写色值、边框、阴影、自造气泡或全屏遮罩。缺变体先扩共享入口。
- 下拉锚定实际按钮，划词锚定真实行框。禁用窗口固定偏移、猜字宽和 `0×20` 假框代替测量。
- 弹窗抓焦并锁住背景，Tab 留在层内，Esc 只退最顶层，关闭还焦。减动态与快速重开同样生效。
- 删除、清空默认聚焦取消。回车不误删，确认所示范围、数量和实际执行集合必须一致。
- 当前层文本输入独占编辑键，中文组字、空值、空历史都不穿透。正文标注只撤当前文章，禁止回退到图库历史。
- 只读外部库与 iCloud 屏蔽资料库写、删、撤回和重做快捷键。禁止设置或清理入口接整目录删除的 `clear_cache`。
- 每条新交互补无焦点快捷键回归，断言后台选区、历史和任务不变。原生网页、输入法和跨窗还焦补隔离真机验证。

## Fullfold 硬红线

- **数据与隐私隔离**：数据真相源只有图库目录里的 `item.json` 与原始文件，`.fullfold/index.db` 与 `cache/thumbs/` 可删重建。禁止硬编码本机路径、个人用户名、密钥/Token/私钥与私人协作链接（示例一律用 `alice`/`bob`/`example`）；任何真实数据、截图、日志与证据不进 git。
- **双版本隔离与扩展优先**：禁止读写用户真实图库与正式设置目录，测试与基准必须隔离 `APPDATA`/`LOCALAPPDATA`/`HOME`。`Fullfold Dev` 固定使用独立 `fullfold-dev` 配置/日志目录与桥端口 `47810–47819`（正式版 `47800–47809`）；扩展优先连正式版。浏览器扩展构建同样分开发版与正式版：`npm run build`（同 `build:dev`）产出带开发名称、开发图标、固定开发公钥（独立扩展 ID）与 `version_name` 后缀的开发版，并快照到 `extension/dist-dev/`；`npm run build:release` 产出无开发标记的正式版，并快照到 `extension/dist-release/`。日常开发保持 `manifest.json` / `package.json` / `package-lock.json` 为已发布基线不升号，只有明确正式发版才 patch +1 并用 `package_release.sh --only-ext` 打包（`extension_version.py` 校验）；`extension/dist-dev/` 与 `extension/dist-release/` 不入库。
- **核心分层与渲染安全**：界面层只经 `Backend` trait + `bg/` 消息通道调用，不阻塞 UI；分层方向与 `ui/` 不绕开 `Backend`/`bg` 由 `scripts/layers.py` 秒级门禁拦截（历史例外按 `scripts/layers_ratchet.json` 只降不涨）。图片按尺寸取缩略图（256/512/1024）并走 `BudgetedImageCache`，网格/缩略图动图走静态首帧 JPEG，阅读器正文/详情画布/速看/灯箱经 `animated_images` 有界帧预算与缓存播放（禁无界 `img(path)` 直连动图原件，动效 AVIF 等暂未解码格式安全回退静态首帧）。GPUI `overflow_hidden()` 不裁圆角：贴边异底或铺满 `img()` 必须配 `inner_border_radius` + `rounded_*`，自定义输入壳加 `.appearance(false)`（`hygiene.py` 强拦）。离线快照 `snapshot::sanitize` 保留 `<head>`/`<style>`，不退回白名单重建。
- **跨端载荷与性能红线**：本地桥载荷限额在 `crates/bridge`、`crates/core/src/capture.rs`、`extension/src/lib/{payload,bridge}.ts` 与 `extension/test/mock-bridge.mjs` 同步，改一处必跑 `python3 scripts/payload_limits.py`。默认不做常驻轮询、全库扫描或自动联网；缓存必须可删重建且衍生文件有上限。
- **功能开发的真实样本与回归**。涉及抓取、快照、阅读器、图库或核心 UI 交互时，开发期间用真实样本核验，并将真机缺陷沉淀为最小回归测试。前台真窗口冒烟（`scripts/smoke_gui.py`）严禁在用户使用桌面时循环弹窗。

## 工具链与验证覆盖

- 工具链固定 `rust-toolchain.toml`（1.100.1），所有 Cargo 命令带 `--locked`（日常增量可用 `cargo check/test --profile quick --locked`），不随手改 `Cargo.lock`。
- **三档自检**：`python3 scripts/check.py --dev` 日常几十秒快检（轻检查 + 受影响 crate 快检，`--fast` 为兼容别名）；不带参数为推送前检查（只验变更影响面与反向依赖约 1～2 分钟，干净工作区退轻检查）；`--full` 为发版前全量校验（`cargo test --workspace --locked`、wasm 门禁、扩展三步、本机 dist 成品自检）。发版另须 `scripts/release_features.py` 保证禁用 `gpui-driver`/`devtools` 与 `--all-features`、全部 `--locked`，并用 `scripts/release_verify.py` 校验成品（见 `docs/RELEASE.md`）。
- **日常开发只做精准验证**：纯逻辑小改仅跑相关自动单测；不跑全量 `--full` 与三端 CI。涉及抓取、快照、阅读器或核心 UI 交互时用真实样本或 `shared-mock/` 核验，并将真机缺陷沉淀为最小回归测试；纯文档/脚本改动跑 `--dev` 即可。
- **按需分层真机实测**：纯逻辑小改仅跑自动单测；
- 凡涉及真实拖拽手势、浏览器跨站交互、视频下载/播放或系统弹窗等容易单测绿但真用翻车的场景，复用现有轻量自动脚本跑 1～2 分钟定向真机实测（不引新重型 E2E 框架、不跑脆弱全量 E2E）。
- **发版即正式发布**。收到明确的「发版」指令后，准备版本号和更新文案并推送正式版本标签；自 v0.1.9 起长期规范为「本机双机直编直发 + Linux 云端打包」：macOS/Windows 在对应本机用现有打包脚本编打，`.github/workflows/release.yml` 只做发版预检并云编上传 Linux（及按需扩展）artifact；三端产物经 `scripts/release_merge.py` 合并校验后由 `scripts/release_publish.py` 先草稿核对再公开并线上验真。单独的本地全量检查、`ci.yml`、发版清单和手工验收按明确要求执行。

## 按需文档路由

- 系统架构、分层依赖与模块真相源：`docs/ARCHITECTURE.md`
- 本地磁盘格式（`item.json`/`library.json`/锁/暂存/索引/标注/Quiet）：`docs/FORMAT.md`
- 发版防翻车手册（前置检查、打包、成品自检、草稿发布与回滚）：`docs/RELEASE.md`
- 构建、打包、门禁脚本、sccache 与三端发版：`CONTRIBUTING.md`
- 视觉原则与共享 Token 入口：`docs/design/DESIGN_SYSTEM.md`
- 共享组件与选型：`docs/design/COMPONENTS.md`
- 焦点与快捷键：`docs/design/FOCUS_AND_SHORTCUTS.md`
- 核心存储与 `Backend` 契约：`docs/CORE-API.md`（以 `crates/core/src/api.rs` 为准）
- 万级库性能基线与复现：`docs/PERFORMANCE-BENCH.md`
- 轻样本库与无焦点巡检：`shared-mock/README.md`、`tools/harness/README.md`
