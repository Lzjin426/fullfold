# Fullfold 无焦点 GUI 自动化测试脚手架（Phase 2：5 维交叉矩阵与发版前门禁）

Phase 2 在 Phase 1（`run.py` 真机剧本、环境隔离）之上交付可运行的 **5 维交叉矩阵 + 6 条核心回归 + 性能红线 + 发版前/后门禁**，并且区分「契约/夹具自测」与「真机矩阵通过」：

- **矩阵 1/2/3 真机执行**：`tools/harness/gui_matrix.py` 驱动带 `devtools` 探针的真实 `fullfold` 窗口，覆盖焦点回流、视频播放中交互、顶栏坐标锁、高分辨率多图夹具缓存/滚动、8 组合 × 9 场景几何与真实截图。
- **矩阵 4 真实样本**：`extension/test/capture-quality/matrix4-export.test.ts` 用生产扩展提取 + 快照清洗代码把真实离线样本（含真实 `<link rel="stylesheet" media="print">`）导出到仓库外目录，再由 headless Chromium 在同视口对照原页与快照；平台组合壳快照只抽查 sanitize，不做整页布局相等比较。
- **矩阵 5 故障注入 + 老图库升级**：扩展 `vitest` 故障路径与 `legacy_upgrade_baseline` 真实执行。
- **性能红线**：`thresholds.json` + `perf_gate.py`，阈值对齐 `tools/perf/thresholds.json` 并收紧平台/CI 叠乘；显式报告无效/缺必需指标直接失败，未传报告为 informational 可选跳过且不计入通过。
- **统一门禁**：`scripts/check.py --matrix`（CI-safe 夹具/真实无 GUI 契约）、`--full --gui --allow-focus-steal`（严格真机 + 全量）、`--full --matrix-ci-safe`（夜间 CI：全量但真机项显式 skip/partial）、`.github/workflows/release.yml` 的 `ci-evidence`（只读校验同仓同 SHA 的 `ci.yml` 最新 attempt 是否同次包含 Full gates + 三端 Rust + 严格 Windows 矩阵全部成功，兼容局部重试；常规 nightly/非严格 dispatch/quick 稍后成功不作废完整成功但不能单独作证；外仓 fork PR 与无关 PR 不作证也不误拦；同 SHA 主线临时进行中的 push 快检限时复查，超时/失败/API 异常仍拒绝；不再重复跑矩阵）、`verify-published`（手动 `verify_published=true` 发版后线上验真），以及本机直发脚本 `scripts/release_publish.py`（发布后自动调用 `release_online_verify.py --online --check-repo-sync`）。
- **发版验真接入**：`scripts/release_online_verify.py --check-repo-sync` 在发版前阻断 README/官网版本漂移；发布后 `--online [--require-extension] --website website/index.html` 校验下载链接、SHA256SUMS、官网与中英 README 同步。官网当前已与最近发布版本同步，发版前须继续随版本同步官网。

## 文件布局

| 路径 | 作用 |
|---|---|
| `tools/harness/gui_matrix.py` | 真机 GUI 矩阵执行器：隔离会话启动、devtools 状态等待/命令驱动、真实 Unicode 键盘/截图；Windows 复用 `scripts/smoke_gui.py`，macOS 夜间路径使用 Swift 找窗 + `screencapture` + `osascript` |
| `tools/harness/matrix.py` | 5 维矩阵 + 核心回归 + 性能红线统一入口；`--gui`、`--allow-focus-steal`、`--build-devtools`、`--strict`、`--perf-report`、`--report`、`--online` |
| `tools/harness/matrix_lib.py` | 平台能力探测、仓库外证据目录、子进程隔离 env、结果模型（`real`/`contract`/`fixture`、`partial`、可选/必需 skip）与 JSON/Markdown 报告 |
| `tools/harness/matrix_catalog.py` | 矩阵/核心回归/几何场景/故障注入/布局视口清单单一真相源 |
| `tools/harness/assertions.py` | 顶栏坐标锁（按信息栏分组）、焦点回流、视频交互、缓存零淘汰、滚动首帧恢复、几何规则、主题 luma、布局与 print 隔离断言 |
| `tools/harness/sample_states.py` | 合成 devtools 状态样本与正反例注入（契约自测） |
| `tools/harness/fixtures.py` | 高分辨率多图夹具（16 图库 + 12 篇多图文章含小红书/公众号样本、视频文章、实况照片、3600×2400 大图、预置高亮）、空库夹具、空白帧检测与布局夹具（Pillow + 标准库） |
| `tools/harness/rw_gaps.py` | RW Gaps 无焦点真窗验收：9 站合成 AI 对话夹具 + 外部仓库固定入口目录夹具 + 独立阅读窗/跨窗同步/安全态剧本（`--self-test` / `--generate-fixtures` / `--plan` / `--run`） |
| `tools/harness/layout_compare.mjs` | 无第三方依赖的 headless Chromium CDP 脚本：本地 HTTP 服务加载导出样本，同视口比对 body/主容器宽度、居中偏移与 `media=print` 隔离 |
| `tools/harness/perf_gate.py` / `thresholds.json` | 性能阈值加载、平台/CI 容差、报告与 perf 指标提取、评估和自测 |
| `tools/harness/scenarios/` | `smoke.txt` + `core-01..06` 六条核心回归剧本 |
| `tools/harness/tests/` | 纯 Python 自测（不启动 GUI、不联网） |
| `extension/test/capture-quality/matrix4-export.test.ts` | 矩阵 4 真实样本生产提取 + sanitize 导出（`FULLFOLD_MATRIX4_OUT` 指向仓库外目录） |
| `scripts/release_online_verify.py` | 发版前 `--check-repo-sync` / 发版后 `--online` 验真（纯标准库） |
| `crates/app/src/devtools/{commands_matrix.rs,matrix_probe.rs}` | 真机矩阵专用 devtools 命令（滚动/搜索/目录/预览/菜单）与探针（缓存保护淘汰、首帧滚动恢复、渲染材质/主题、焦点文本） |

## 统一入口与结果语义

```bash
# 快速契约/夹具/无 GUI 真实项（不启动真窗口；真机项显式 skipped/partial，不假绿）
python tools/harness/matrix.py --all --ci-safe
python scripts/check.py --matrix

# 真机矩阵（Windows 隔离桌面/VM 或 macOS 夜间闭环；debug devtools 可自动构建）
python tools/harness/matrix.py --all --gui --allow-focus-steal --build-devtools --strict
python scripts/check.py --matrix --gui --allow-focus-steal

# 发版前全量：--full 默认 --strict；未传 --gui 时 Windows 必需真机项按缺测失败
python scripts/check.py --full --gui --allow-focus-steal --perf-report <metrics.json>

# 夜间 CI 全量：矩阵按 CI-safe 非严格运行（真机项显式 skip/partial，不当作通过）
python scripts/check.py --full --matrix-ci-safe

# 单个矩阵 / 规则自测
python tools/harness/matrix.py --matrix 1,2,3,core --gui --allow-focus-steal --binary target/debug/fullfold.exe
python tools/harness/matrix.py --self-test
python tools/harness/perf_gate.py --self-test
python tools/harness/fixtures.py --self-test
```

状态语义：
- 检查项带 `kind`：`real`（真机/真实运行）、`contract`（契约自测）、`fixture`（夹具/注册表预检）；报告明确区分，契约通过不计作真机通过。
- 矩阵状态：全通过 `pass`；有必需/可选跳过但无失败 `partial`；有失败 `fail`；全跳过 `skip`。
- `--strict`：任一必需项 `fail`/缺测 `skip`/`partial`（含必需跳过）判失败；仅「平台可选跳过」（如 iCloud 授权、未启用在线授权）允许并列入报告，不计入通过。
- 未传 `--perf-report` / `--report` 时 `perf.metrics` 为 informational 可选跳过并明确提示；显式传入但文件不存在、JSON 非法、缺必需指标或空 metrics 均判失败。
- 退出码：`0` 无失败（非 strict 允许 skip）；`1` 有失败或 strict 必需缺测；`2` 用法/环境错误。报告默认写入仓库外 `fullfold-evidence/matrix/`；`--out` 指向仓库内会被拒绝。

### CI / 发版接入

- `.github/workflows/ci.yml`：
  - `push` / `pull_request` 只跑 `quick` job：安装 `python3-pil` 后执行 `python3 scripts/check.py --dev`（轻检查含 `matrix.py --self-test`；扩展变更时 `npm test`，覆盖真实样本导出测试）；
  - `schedule`（夜间）/ 手动 `workflow_dispatch` 跑全量：`full-gates` 执行 `python3 scripts/check.py --full --matrix-ci-safe`（轻检查、CI-safe 矩阵、workspace 测试、wasm 门禁、扩展测试/构建/真桥联调；独立检查失败继续收集并汇总），另有 Linux/Windows/macOS 三端 Rust 矩阵（`cargo test --no-fail-fast` 在目标失败后继续并汇总，同时仍跑 `cargo check`）；Windows 严格真机矩阵不在夜间默认路径，只在 `workflow_dispatch` 的 `run_windows_strict_matrix=true` 时与 Full gates/三端同次运行（合入前可在目标分支手动 dispatch；发版可信证据要求该次运行最新 attempt 全部成功，兼容局部重试）。
- `.github/workflows/release.yml`（tag 推送 / 手动触发）：
  - `ci-evidence` 只读复用同仓库同 SHA 的 `ci.yml` 完整严格成功记录：同一次手动 `workflow_dispatch`（`run_windows_strict_matrix=true`）运行的最新 attempt 必须同时包含 Full gates + 三端 Rust + 严格 Windows 矩阵且全部成功；兼容局部重试，常规 nightly/非严格 dispatch（仅 strict 正常 skipped）/quick 稍后成功不作废已有完整成功但不能单独作证，外仓 fork PR 与无关 PR 不作证也不误拦；拒绝跨运行聚合、不同 SHA/仓库、quick-only、跳过/失败/运行中、旧成功掩盖新失败与 API 异常；同 SHA 主线临时进行中的 push 快检限时复查（`--wait-quick-seconds 600`），超时/失败/API 异常仍拒绝，手动入口保留复查；缺证据直接阻断并提示先补跑；
  - `hygiene` 保留发布专用校验：`release_online_verify.py --tag "$TAG" --check-repo-sync`（官网/README 未同步明确阻断）、卫生/分层/特性白名单/版本/许可/样本库与 `release_merge.py` / `release_publish.py` 等规则自测；独立校验全部汇总；
  - 不再在 `release.yml` 重复执行 `matrix`（CI-safe）或 `matrix-windows`（严格真机）：Windows 严格矩阵由 `ci.yml` 的 `matrix-windows-strict`（windows-2025，先执行 `Set-DisplayResolution -Width 1920 -Height 1080 -Force` 并校验可用区 ≥1440×900，执行 `matrix.py --build-devtools --all --gui --allow-focus-steal --strict`）提供并作为上述可信证据的一部分；
  - `linux` / `extension` 在 `hygiene` 与 `ci-evidence` 通过后并行构建上传带 `SHA256SUMS.txt` 片段的 `release-linux` / `release-extension` artifact（失败不上传），不再云端编打 macOS/Windows 也不再直接发布；三端产物由双机本机编打后经 `scripts/release_merge.py` 合并、`scripts/release_publish.py` 草稿核对后直发；
  - `verify-published`：手动 `verify_published=true` 时运行 `release_online_verify.py --tag "$TAG" --online --website website/index.html --check-repo-sync`，扩展发版时追加 `--require-extension`；本机 `release_publish.py` 公开后也会自动执行同一线上验真，失败返回非零并提示回滚。

## 5 维矩阵与真机覆盖

| 矩阵 | 真实运行路径 | 能力缺失/平台专属 |
|---|---|---|
| 矩阵 1 跨功能状态交叉 | 真机 `gui_matrix._run_focus_session`（快照视图→新建文件夹中文输入+真实 Esc；实况照片快看→Ctrl+F 搜索英文；原位视频播放→切回文章标注备注中文）；`_run_video_topbar_session`（视频播放中 `···` 菜单/标注面板/正文滚动与进度单调，菜单/标注/滚动/信息栏反复开关顶栏坐标锁） | 必须显式 `--gui` 且平台/触点允许；否则显式 required skip |
| 矩阵 2 真实量级缓存与闪烁 | 真机高分辨率多图夹具（16 图库 + 12 篇多图文章含 3 篇小红书/3 篇公众号样本、本地视频、实况照片、3600×2400 大图）；图库中段滚动→切剪藏→切回首帧 `restore` 探针与当前偏移；连续 10 篇多图正文滚动+帧抓取；大图快看；缓存保护项淘汰=0；空白帧检测 | iCloud 快看需 macOS Photos 授权 → 可选 skip 并列入清单 |
| 矩阵 3 几何与主题适配 | 真机 8 组合（1040/1440 × light/dark × glass/solid）× 场景：gallery、clips-reader、snapshot、date-filter、annotation-panel、video-menu、settings-disk-space、empty-two-pane（独立空库、禁用开发样例自动补种）；真实截图非空白、theme/luma/render 材质校验；iCloud 详情顶栏跳过并列出 | iCloud 详情顶栏需 macOS Photos 授权与真实图库 → 可选 skip；Linux 无桌面截图能力 → 显式 skip |
| 矩阵 4 真实网站剪藏与快照 | 注册表检查（`live-urls.json` ≥17 条/≥4 类平台/字段完整；`scenarios.ts` ≥20 场景且测试文件存在；授权清单结构完整且 `offlineResults=false`）；真实 `snapshotMedia.test.ts`；`matrix4-export.test.ts` 走生产提取+sanitize 导出 11 组真实样本（含真实 `<link media=print>` 样本）到仓库外；headless Chromium 对 9 组整页可对照样本做同视口 body/主容器宽度/居中偏移（≤2px，隐藏滚动条占位）与打印态隔离（print-link 样本打印主宽 640）；知乎/微博平台组合壳快照只做 sanitize 抽查 | `--online` 且授权清单 `enabled=true` 且有样本时按样本执行 `run-live-urls.mjs --only <id>`；未授权/未传 `--online` 显式 skip（未传为可选，`--online` 下未授权为必需缺测） |
| 矩阵 5 故障与异常注入 | 契约源检查 + 11 个老图库夹具预检 + 6 个用例真实执行（5 组扩展故障 `vitest` + `cargo test --profile quick --locked -p fullfold-core --test legacy_upgrade_baseline`） | 无（需要 `npm ci` 与 cargo） |

6 条核心回归 `core-01..06` 与矩阵 1-5 一一映射：`core-01..04` 在 `--gui` 下复用对应真机执行结果（缺失时显式 required skip，strict 失败）；`core-05` 组合矩阵 4 的真实导出/布局/打印单测结果；`core-06` 组合矩阵 5 的真实 vitest 与老图库升级结果。

## 性能红线

`tools/harness/thresholds.json` 单一阈值源，`perf_gate.py` 提取与评估：

| 指标 | smoke 上限 | full 上限 | 来源 |
|---|---|---|---|
| `startup_warm_open_ms` | 100 ms | 50 ms | `tools/perf` `open.warm_ms` 或 `BOOT` |
| `filter_query_p95_ms` | 600 ms | 300 ms | `tools/perf` 各 `query.*.p95_ms` 最大值 |
| `frame_interval_p95_ms`（非必需） | 40 ms | 34 ms | harness 报告 `FRAME_DT`/`bench` |
| `scroll_response_p95_ms`（非必需） | 160 ms | 120 ms | harness `bench` 步骤耗时 |
| `article_first_open_ms`（非必需） | 30000 ms | 15000 ms | `tools/perf` `scene.reader-scroll.article_first_open_ms` |

- 平台容差：`darwin` +10%、`win32` +25%、`linux` +30%；CI 环境额外 +25%（最大叠乘 1.5625x，避免过松放过断崖式退化）；阈值依据见 `thresholds.json` 的 `calibration`，对齐 `tools/perf/thresholds.json` 现有基线并保留 2–3 倍机器余量。
- 显式传入 `--perf-report` 时必须含 `startup_warm_open_ms` 与 `filter_query_p95_ms`；显式传入 `--report` 解析失败/无指标由 `evaluate` 必需缺测判失败；仅未传任何报告时为 informational 可选跳过（报告 partial + 明确提示，不计入通过）。
- 夜间/发版：`python tools/harness/matrix.py --all --ci-safe --perf-report <tools/perf metrics.json> --report <harness report.json> --strict`（或 `scripts/check.py --full --gui --allow-focus-steal --perf-report ...`）。

## 真机运行前提与隔离

- 隔离：每个会话独立工作目录，重定向 `APPDATA` / `LOCALAPPDATA` / `HOME` / `USERPROFILE` / `TEMP` / `TMP` / `FULLFOLD_LOG_DIR` 与 `FULLFOLD_DEMO_LIB`，绝不读写真实图库与正式设置目录；证据/截图写入 `--out`（仓库外）；夹具库生成在系统临时目录并拒绝仓库内路径。
- 空库夹具预置 `.fullfold/dev-samples.json`（version 1 / items []），保持空态；应用启动已不再自动补种开发样例，显式 `dev-samples --seed` 也不会向该空夹具写入。
- Windows：在隔离桌面/VM 使用 `--gui --allow-focus-steal --build-devtools`（或显式 `--binary`）；脚本会置前真实窗口并注入真实 Unicode 键盘/鼠标事件。勿在用户正在使用的桌面循环弹窗。
- macOS 夜间闭环：Swift 辅助找窗/置前 + `screencapture` + `osascript`（需「辅助功能」与「屏幕录制」授权）；iCloud 详情/AI 授权相关场景为可选 skip 并输出清单，待夜间闭环补真机。
- Linux：无桌面截图/焦点能力时 matrix1/2/3 真机项显式 skip（strict 下失败），不伪装通过。

## 本机验证记录（Windows 11 x64，2026-12-23 返修改动）

- 真实 debug 构建：`cargo build -p fullfold-app --features devtools --locked` 成功。
- 真机矩阵（隔离夹具库，仓库外输出；`python tools/harness/matrix.py --all --gui --allow-focus-steal --strict --binary target/debug/fullfold.exe` 退出码 0，必需跳过 0 / 可选平台跳过 6）：
  - matrix1：`pass`（3 个检查项，focus 3/3 步真实中英文输入、视频播放中菜单/标注/滚动进度单调不归零、顶栏坐标锁信息栏/标注/视频状态全 0px）。
  - matrix2：`partial`（36 项通过 / 1 项平台可选 iCloud 跳过；高分辨率夹具 3600×2400、中段滚动 520px 切回首帧 `restore first_top=520`、10/10 篇多图正文滚动、缓存保护项淘汰 0、9 张真实截图无空白帧）。
  - matrix3：`partial`（80 项通过 / 1 项平台可选 iCloud 跳过；8 组合 × 8 可运行场景真实截图与几何、空态独立库 total=0、浅/深色真实截图像素亮度差通过）。
  - matrix4：`partial`（5 个检查项通过 / 1 项未授权在线可选跳过；11 组真实样本生产导出、9 组同视口布局一致、真实 `<link media=print>` 样本屏幕态隔离 + 打印态 640px）。
  - matrix5：`pass`（5 组扩展故障 vitest + 老图库升级 cargo 真实执行，9 个检查项通过）。
  - core-regressions：`partial`（core-01/02/05/06 真实通过，core-03/04 复用真机结果并各带 1 项平台可选 iCloud 跳过；2 项契约自测单独标记 `kind=contract`）。
  - perf-redlines：`partial`（配置校验通过；未采集真机 perf 报告时 `perf.metrics` 为 informational 可选跳过并明确提示）。
- 自测：`matrix.py --self-test` 28 项通过（含 perf_gate 17 项规则自测、阻断 4 正反例：显式缺失/非法 JSON/缺必需指标/空 metrics 失败、未传可选跳过、报告父目录自动创建、分类聚合与可选 skip 语义）。
- 扩展：`npm test` 85 文件通过 / 970 tests 通过（1 skipped），含新增 `matrix4-export.test.ts`。
- 其他门禁：`check.py --dev`、`--matrix`、`scripts/hygiene.py`、`layers.py`、`payload_limits.py`、`version_assets.py --check`、`macos_release_gate.py --self-test`、`release_features.py --self-test`、`release_online_verify.py --self-test`、YAML 解析、`bash -n` 均通过。

### 尚需平台/外部环境验证

- macOS 夜间闭环：矩阵 1/2/3 真机截图与焦点输入（含 iCloud 详情/AI 授权场景）；当前在 Windows 上以可运行路径 + 可选 skip 显式记录。
- 授权真实站点在线核对：`--online` 已按 `real-network-authorized.json` 实现真实遍历路径；当前清单 `enabled=false / samples=[]`，因此明确 skipped（`--online` 下按必需缺测处理）。
- 真机性能报告：本机未采集 `tools/perf` `metrics.json`；`perf.metrics` 报告为 informational 可选跳过，需夜间/发版传入真实报告。
- 实际发版后线上验真：`release_online_verify.py --online` 需真实 GitHub Release 与已同步官网（`website/index.html` 桌面直链已与最近发布版本同步，`--check-repo-sync` 会在官网/README 漂移时阻断发版）。

## RW Gaps 无焦点验收（独立阅读窗 / 外部仓库固定入口 / AI 对话）

`tools/harness/rw_gaps.py` 补齐三项已合入能力的真窗验收能力；夹具全部在仓库外临时目录合成，环境隔离复用 `run.py`（重定向 `HOME/APPDATA/LOCALAPPDATA/USERPROFILE/TEMP/TMP/FULLFOLD_LOG_DIR/FULLFOLD_DEMO_LIB`，剥离敏感/联网/真实库相关环境变量，不联网、不读真实图库/设置/钥匙串）。

### 运行步骤（macOS，无焦点）

```bash
# 1. 纯 Python 自测（任何平台；不启动 GUI）
python3 tools/harness/rw_gaps.py --self-test

# 2. 需要带 devtools + gpui-driver 的 debug 二进制
cargo build -p fullfold-app --features devtools,gpui-driver --locked

# 3. 无焦点真窗验收（macOS：gpui-kit driver 1.0.0 后台 Prohibited + Metal 离屏截图）
python3 tools/harness/rw_gaps.py --run \
  --binary target/debug/fullfold \
  --out /tmp/fullfold-ab-20261225/rw-gaps

# 仅跑外部仓库固定入口定向真窗（shutdown 自动执行）
python3 tools/harness/rw_gaps.py --run --only external-mount \
  --binary target/quick/fullfold \
  --out /tmp/fullfold-ab-20261225/rw-gaps-ext

# 只展开剧本结构/限制（不启动 GUI，任何平台）
python3 tools/harness/rw_gaps.py --plan

# 仅生成合成夹具（输出目录必须位于仓库外）
python3 tools/harness/rw_gaps.py --generate-fixtures /tmp/rw-gaps-fixtures
```

- 退出码：`0` 全部检查通过；`1` 存在失败项；`2` 用法/环境/启动守卫拒绝。报告与截图写入 `--out`（仓库外），包含 `report.json`、`report.md`、`shots/*.png`、`states/*.json`；失败时保留隔离工作目录便于排查。
- Windows/Linux 不具备后台免焦点/离屏截图能力，`--run` 默认拒绝；仅在隔离 VM/Sandbox 显式加 `--allow-focus-steal` 运行，日常在 Windows 只跑 `--self-test` / `--plan`。
- 剧本覆盖：
  - **独立阅读窗**：真实更多菜单点击开窗、单排共享阅读工具栏（置顶/归档/更多/信息栏同处 52px 顶栏、Mac 红绿灯安全区避让、无重复标题栏/第二排/冗余关闭 X）、拖出松手状态机开第二窗、同篇去重唤前计数、真实点击置顶/共享更多/Esc/定位/窗口关闭快捷键（Mac ⌘W）、尺寸记忆（760×820 宽窗与 420×520 窄窗）、窄窗收纳次要工具进共享更多且按内容能力（视频不出现文章排版/翻译/标注）、窄窗点击排版弹层保持打开与 Esc 只关该层、主题跨窗实时同步（已开独立窗随主窗/独立窗设置切换）、新开窗深色主题、跨窗高亮/批注双向同步、翻译缓存跨窗同步 + 双语入口、回收站/恢复/彻底删除安全态与真实按钮恢复/关闭、主窗回归、窗内真实 driver 拖拽不误开、图片对照窗拖出（`compare_windows`）。
  - **外部仓库固定入口**：真实点击侧栏外部仓库 `+` 与一级菜单行；校验菜单条目齐全与顺序（Quiet 仓库、Obsidian 仓库、Logseq 仓库、思源笔记、iCloud 照片（按能力）、Eagle 图库、分隔线、挂载本机文件夹…）及常规/1040×660 窄窗不越界，并确认已移除的截图目录/Telegram 入口不再出现；真实点击 Logseq/思源/挂载本机文件夹入口打开各自固定类型 420px 弹窗，核对无来源预设下拉与两个锁定开关、必要控件与只读声明；根焦点与名称输入框 Esc 关闭、关闭还焦根层；浅/深/窄窗截图；经 `mount=inject:<path>` 替代系统 rfd 后真实点击「选择」走完全相同校验/扫描根/默认名/提交路径；Logseq/思源/挂载本机文件夹 挂载；空目录；错误态（`LogseqNotVault`/`LogseqAssetsMissing`/`SymlinkEscape`/`SiYuanInternalDir`/`SiYuanAssetsMissing`）；越界符号链接跳过计数且不泄漏文件；重复归一（符号链接别名 / `./` / `../` / 大小写变体）；权限丢失保留列表离线横幅 + 真实点击「重新连接」恢复；断开/重连；隔离 `settings.json` 预置旧配置 `kind=screenshots` / `kind=telegram` 时旧挂载仍载入侧栏并可只读浏览；源目录逐文件 sha256 / mtime / 权限指纹不变。
  - **AI 对话阅读器**：9 站合成条目（平台/模型/2 轮、提问块面、thinking 默认折叠、代码语言、行内/块级公式、表格、来源链接、图片 alt/prompt），逐篇打开校验状态；真实点击 / Space / Enter 展开折叠思考块；划词高亮与批注双向同步；翻译入口与双语模式；复制引用（剪贴板回读探针）、复制给 Agent、导出入口；非 chat 普通文章回归。
- 边界与已知局限：
  - 不访问真实站点；9 站仅验证合成结构，真实站点活页仍标未验。
  - `gpui-kit` 1.0.0 driver 拒绝视口外目标坐标（`outside the window`），因此「拖出窗外开窗」由 devtools-only 命令 `popout=drag_open:<id>` / `popout=drag_image:<id>` 把越界松手帧交给真实 `note_compare_drag_library` + `handle_compare_drag_release` 状态机；另用 driver 真实窗内拖拽做反向断言（不误开、不改唤前计数）。
  - macOS 不适用 Windows `\\?\` 前缀与 NTFS junction；脚本用符号链接别名与规范化路径验证去重/越界拒绝，Windows 路径语义仍由核心单测覆盖。
  - 主题跨窗同步覆盖已开独立窗（主窗或独立窗设置切换都会同步到另一窗）；新开独立窗按持久化设置加载主题。
  - 外部仓库一级菜单中 Quiet/Obsidian 进入各自选择器，iCloud 照片/Eagle 会触发 PhotoKit/系统目录选择器，均不在本外部目录弹窗验收的点击范围；脚本校验这些菜单行可达、顺序与不越界，挂载弹窗固定类型入口（Logseq/思源/挂载本机文件夹）全部真实点击覆盖；截图目录/Telegram 已从新菜单移除，仅通过预置隔离旧配置验证旧挂载兼容与只读浏览。
