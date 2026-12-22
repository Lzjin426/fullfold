# Fullfold 无焦点 GUI 自动化测试脚手架（Phase 2：5 维交叉矩阵与发版前门禁）

在 Phase 1（gpui-driver 进程内驱动、`run.py` 纯文本剧本、环境隔离）之上，Phase 2 交付：

- **5 维防翻车交叉矩阵**：跨功能状态、真实量级缓存与闪烁、几何与主题、真实网站剪藏与快照、故障与异常注入；
- **6 条核心回归剧本**（`scenarios/core-01..06`）与**性能红线阈值**（`thresholds.json` + `perf_gate.py`）；
- **统一发版前门禁入口**：`tools/harness/matrix.py --all --ci-safe`、`scripts/check.py --matrix`、`scripts/check.py --full` 与 `.github/workflows/release.yml` 的 `matrix` job（`publish` 依赖它）；
- **工程交付防呆**：`scripts/artifact_verify.py`（打包产物 SHA-256/关键符号验真，接入 `build_app.sh` / `package_release.sh`）与 `scripts/release_online_verify.py`（发版后线上链接/校验和/双语与官网同步验真；离线自测默认不联网）。

## 文件布局

| 路径 | 作用 |
|---|---|
| `tools/harness/run.py` | Phase 1 剧本解析、干跑展开、隔离库复制、环境隔离、stdin 驱动与报告落盘 |
| `tools/harness/matrix.py` | 5 维矩阵 + 核心回归 + 性能红线统一入口；默认报告写系统临时目录，`--out` 指向仓库内会被拒绝 |
| `tools/harness/matrix_lib.py` | 平台能力探测、仓库外证据目录、子进程隔离 env、统一报告（JSON/Markdown，显式列出 skipped 原因） |
| `tools/harness/matrix_catalog.py` | 矩阵/回归/场景/几何组合/故障注入映射/性能指标的单一真相源 |
| `tools/harness/assertions.py` | 顶栏坐标锁定、焦点回流、视频交互、缓存零淘汰、滚动首帧恢复、几何规则、主题 luma、布局对照断言 |
| `tools/harness/sample_states.py` | 合成 devtools 状态探针样本（与 `tools/harness/devtools` 状态同构）与正反例注入 |
| `tools/harness/fixtures.py` | 高分辨率多图合成夹具、连续抓帧空白检测、布局对照 HTML 夹具（Pillow + 标准库） |
| `tools/harness/layout_compare.mjs` | 无第三方依赖的 headless Chromium CDP 脚本，同视口比对原网页 vs 快照的 body/主容器宽度、居中偏移与 `media=print` 隔离 |
| `tools/harness/perf_gate.py` | 性能阈值加载、平台/CI 容差、报告与 perf 指标提取、评估和自测 |
| `tools/harness/thresholds.json` | 性能红线阈值与跨平台容差配置 |
| `tools/harness/scenarios/` | `smoke.txt`（Phase 1）+ `core-01..06` 六条核心回归剧本 |
| `tools/harness/tests/` | 纯 Python 自测（不启动 GUI、不联网） |
| `tools/harness/README.md` | 本文件 |
| `scripts/artifact_verify.py` | 本地开发版/正式包二进制 SHA-256 一致性与关键符号/配置项验真、陈旧产物清理 |
| `scripts/release_online_verify.py` | 发版后线上资产 HTTP 200/非空字节数、`SHA256SUMS.txt` 完整、官网与中英 README 版本同步 |
| `crates/app/src/devtools/matrix_probe.rs` | `devtools` 状态 JSON 新增 `matrix` 段（缓存保护淘汰计数、滚动恢复现场、焦点/输入状态） |

## 统一入口

```bash
# 全矩阵 CI-safe 门禁（Windows/Linux 可直接跑；macOS 专属项显式 skipped）
python tools/harness/matrix.py --all --ci-safe

# 单矩阵 / 分组
python tools/harness/matrix.py --matrix 4
python tools/harness/matrix.py --matrix core,perf

# 发版前门禁接入（scripts/check.py）
python scripts/check.py --matrix        # 只跑统一矩阵门禁
python scripts/check.py --full          # 轻检查 + 矩阵门禁 + cargo test --workspace --locked + wasm + 扩展 + dist 自检
python scripts/check.py --dev           # 快速档：仅追加毫秒级规则自测，不跑矩阵

# 规则自测（全部离线、不联网、不启动 GUI）
python tools/harness/matrix.py --self-test
python tools/harness/perf_gate.py --self-test
python tools/harness/fixtures.py --self-test
python tools/harness/run.py --self-test
```

`matrix.py` 退出码：`0` 无失败（skipped 不算失败），`1` 有失败或 `--strict` 下存在 skipped，`2` 用法/环境错误。`--strict` 供 macOS 夜间全量闭环使用；`--ci-safe` 附加 CI 性能容差，不改变跳过语义。报告写入 `fullfold-evidence/matrix/<UTC>-<pid>/matrix-report.{json,md}`（仓库外），`--out` 指向仓库内会被拒绝。

### CI 接入

- `.github/workflows/release.yml` 新增 `matrix` job（ubuntu-latest，安装 `python3-pil`、`npm ci --prefix extension`，运行规则自测与 `matrix.py --all --ci-safe`），并加入 `publish.needs`；矩阵失败或未跑完不会发布。macOS/Windows/Linux 打包 job 与 `macos-26` / `macos_release_gate.py` 约束不变。
- `.github/workflows/ci.yml` 的卫生 job 追加 `artifact_verify.py --self-test` 与 `release_online_verify.py --self-test`（纯标准库，秒级）。
- 全部门禁与发版脚本中的 cargo 命令继续显式带 `--locked`，发布构建不启用任何非默认特性（由 `scripts/release_features.py` 扫描）。

## 5 维矩阵

| 矩阵 | 实现入口 | 当前机器可执行的确定性检查 | 真机/平台专属项（显式 skipped） |
|---|---|---|---|
| 矩阵 1 跨功能状态交叉 | `run_matrix1` | 剧本解析（`core-01`/`core-02`）；断言契约正例 + 注入 1px 顶栏偏移反例；状态探针字段覆盖 | 原生子视图（快照/视频/实况）返回后中英文输入法焦点回流；视频播放中段 `···` 菜单/标注面板/滚动不中断且不被视频遮挡；反复开关面板顶栏按钮 X/Y 偏移 0px（需 macOS 夜间闭环或隔离 Windows VM + `--gui --binary <debug fullfold>`） |
| 矩阵 2 真实量级缓存与闪烁 | `run_matrix2` | 剧本解析（`core-03`）；缓存保护项淘汰=0 正例/注入 1 次淘汰反例；滚动首帧目标偏移正反例；生成高分辨率夹具（默认 16 图库 + 6 篇多图文章各 4 张内联图 + 3600×2400 大图）；空白帧检测器（正常图+纯白帧） | 剪藏↔图库中段切换首帧滚动偏移；连续 10 篇多图剪藏；大图/iCloud 快看（需真窗口滚动与连续抓帧） |
| 矩阵 3 几何与主题适配 | `run_matrix3` | 剧本解析（`core-04`）；8 组合（1040/1440 × 浅/深 × 玻璃/实色）× 9 场景状态规则正例 + 注入面板越界/重叠/顶栏溢出等反例；主题明暗 luma 契约（PIL 临时图） | 真机 8×9 场景几何遍历与截图；iCloud 详情顶栏需 macOS Photos 授权与真实图库（标记 `darwin-apple-photos`，非 macOS skipped） |
| 矩阵 4 真实网站剪藏与快照 | `run_matrix4` | 真实扩展 `snapshotMedia.test.ts`（`@media print` 隔离）；`capture-quality` 注册表与授权清单结构；headless Chromium 同视口（1280×900）原网页 vs 快照布局对照，校验屏幕态 `printMedia=false`、`body`/主容器宽度与居中偏移容差 ≤2px、打印态保留 | 17+ 公开真实站点在线核对（需 `authorized-samples.json` 启用与外部浏览器/网络环境，默认 skipped 不假绿） |
| 矩阵 5 故障与异常注入 | `run_matrix5` | 剧本解析（`core-06`）；7 个故障注入测试文件关键断言契约；11 个老图库夹具完整性与只读物化；4 组扩展 vitest 真实执行（桥接悬空/超时、浮条硬超时/Esc/× 关闭、断网离线队列不误报、损坏图片/HTML 错误页/超大视频被如实记 failed）；`cargo test --profile quick --locked -p fullfold-core --test legacy_upgrade_baseline` | 无（全部 CI-safe 实跑） |

矩阵 4 的在线真实站点核对保留 `--online` 接口，但不作为默认门禁（避免在 CI 中联网抓取第三方站点）；授权清单与样本说明见 `extension/test/capture-quality/`。

### 6 条核心回归剧本

| 剧本 | 覆盖 | 对应矩阵 |
|---|---|---|
| `core-01-focus-return.txt` | 快照/视频/实况返回后侧栏新建文件夹/搜索框/备注中英文输入与焦点 | 矩阵 1、2 |
| `core-02-video-interaction.txt` | 视频播放中段点右下 `···`、开关标注面板、滚动正文不中断不归零 | 矩阵 1、2 |
| `core-03-cache-flicker.txt` | 剪藏↔图库中段切换、连续 10 篇多图、大图/iCloud 快看首帧滚动恢复与无空白帧 | 矩阵 2 |
| `core-04-geometry-theme.txt` | 1040/1440 × 浅/深 × 玻璃/实色遍历 6 核心页与关键弹层几何 | 矩阵 3 |
| `core-05-real-site-snapshot.txt` | 真实站点剪藏 vs 快照同视口布局、`media=print` 不泄漏到屏幕态 | 矩阵 4 |
| `core-06-faults-legacy-upgrade.txt` | 桥接悬空/断网/损坏图片/大视频/浮条硬超时退出/老图库升级 | 矩阵 5 |

剧本均通过 `run.py` 的 `parse_plan` / `is_graceful_exit_step` 解析校验；真机执行走 Phase 1 的 `run.py`（macOS 无焦点路径或隔离 VM `--allow-focus-steal`）。

## 性能红线

`tools/harness/thresholds.json` 为单一阈值源，`perf_gate.py` 负责提取与评估：

| 指标 | smoke 上限 | full 上限 | 来源 |
|---|---|---|---|
| `startup_warm_open_ms`（热启动打开） | 100 ms | 50 ms | `tools/perf` 的 `open.warm_ms` 或 `run.py` `BOOT` |
| `filter_query_p95_ms`（过滤查询 p95） | 600 ms | 300 ms | `tools/perf` 各 `query.*.p95_ms` 最大值 |
| `frame_interval_p95_ms`（帧间隔 p95） | 40 ms | 34 ms | harness 报告 `FRAME_DT`/`bench` |
| `scroll_response_p95_ms`（滚动响应 p95） | 160 ms | 120 ms | harness `bench` 步骤耗时 |
| `article_first_open_ms`（阅读器文章首次打开） | 30000 ms | 15000 ms | `tools/perf` 的 `scene.reader-scroll.article_first_open_ms` |

- 平台容差：`darwin` +25%，`win32` +65%，`linux` +70%；CI 环境在此基础上再放宽 60%（`--ci-safe` / `--ci`），上限乘 `(1+pct)`、下限除 `(1+pct)`，避免慢 CI 误伤；
- 必需指标缺失（`required: true`）判失败；非必需指标缺测显式 `skip`，不假绿；
- 真机/基准数据通过 `matrix.py --all --perf-report <tools/perf metrics.json> --report <run.py report.json>` 评估，默认无报告时性能项显式 skip；`perf_gate.py --self-test` 覆盖 p95 最近秩法、容差、必需项缺失、报告/基准提取等 17 项规则。

## 真机能力与跳过清单

`matrix_lib.detect_capabilities` 探测 `fullfold` 二进制、`--allow-focus-steal`、无焦点/离屏平台、Node/vitest、cargo、headless Chrome/Edge/Chromium，并在报告中写明 notes。Windows/Linux 默认不启动真实 GUI 窗口（防止抢焦点），即使检测到二进制也需显式 `--gui --binary <debug fullfold>` 且平台允许。

> 说明：`--gui` 已预留真机执行挂载点（`load_gui_matrix()`），但本批未交付 `gui_matrix.py` 真机运行器；即使传入 `--gui --binary`，缺少运行器时也会显式 `skip` 并说明需 macOS 夜间闭环补跑，不会抛异常或假绿。真机断言、剧本、状态探针与契约均已就绪。

| 检查项 | Windows 本机（无 debug 二进制） | macOS 夜间闭环 | 隔离 Windows VM / Linux 无头 |
|---|---|---|---|
| 矩阵 1 真机焦点/视频/顶栏 | skipped（说明原因） | 待补 `gui_matrix.py`；当前显式 skip | 同左（VM） |
| 矩阵 2 真机缓存/滚动/快看 | skipped | 待补 `gui_matrix.py`；当前显式 skip | 同左（VM） |
| 矩阵 3 8×9 真机几何遍历 | skipped | 待补 `gui_matrix.py`；iCloud 场景需 Photos 授权 | 同左 |
| 矩阵 4 真实站点在线核对 | skipped（授权清单未启用） | 需授权与浏览器环境 | 需授权与浏览器环境 |
| 其余确定性/契约/故障注入/老图库升级 | 全部实跑通过 | 可执行 | 可执行 |

## 隔离与证据规则（硬红线）

- 所有夹具、截图、矩阵报告和临时工作目录默认写入系统临时目录；`--out` 指向仓库内会被拒绝；报告与证据不进 git。
- `isolated_child_env` 将 `APPDATA` / `LOCALAPPDATA` / `HOME` / `USERPROFILE` / `XDG_*` / `TEMP` / `TMPDIR` / `FULLFOLD_LOG_DIR` 重定向到临时工作区，并剔除 `FULLFOLD_DEMO_LIB` / `FULLFOLD_PERF` / 外部 CLI 等宿主变量。
- 仅两处按需恢复宿主工具链定位（不写真实图库/正式设置）：Windows Chrome 拒绝 `HOME` 被改的 DevTools 连接，因此 `layout_compare.mjs` 只对 Chrome 子进程保留宿主 `HOME`/`USERPROFILE`（仍使用临时 `--user-data-dir`）；Cargo/sccache 需要宿主 `HOME` 读取 `~/.cargo/config.toml`，因此 `legacy_upgrade_baseline` 子进程仅恢复 `HOME`/`USERPROFILE`（APPDATA/LOCALAPPDATA/TEMP 仍隔离，测试自身只用 tempfile）。
- 矩阵 5 老图库夹具复制到临时目录再物化（`meta` → `.fullfold`），断言源夹具字节不变。
- 扩展故障注入测试使用 jsdom + 假 fetch，不访问网络、不读写真实扩展存储/用户图库。

## 本机验证记录（Windows 11 x64，2026-12-23）

- `python tools/harness/matrix.py --all --ci-safe`：**通过**（exit 0，约 12–17 秒，视缓存而定）
  - matrix1 `pass=2 fail=0 skip=3`（m1.gui-focus / m1.gui-video / m1.gui-topbar-lock skipped）
  - matrix2 `pass=3 fail=0 skip=3`（高分辨率夹具生成、缓存/滚动契约、空白帧检测通过；m2.gui-* skipped）
  - matrix3 `pass=3 fail=0 skip=1`（8×9 状态契约、luma 契约、剧本解析通过；m3.gui-sweep skipped）
  - matrix4 `pass=4 fail=0 skip=1`（注册表 + 真实 `snapshotMedia.test.ts` + headless Chrome 布局对照等 4 项通过；m4.real-sites-online skipped）
  - matrix5 `pass=9 fail=0 skip=0`（5 组扩展故障注入 vitest + 11 夹具预检 + `legacy_upgrade_baseline` cargo 测试通过）
  - core-regressions `pass=2 fail=0 skip=1`；perf-redlines `pass=1 fail=0 skip=1`（无真机 perf 报告）
- `python tools/harness/matrix.py --self-test`：24 项 unittest 通过（含 `perf_gate.py` 17 项规则自测）。
- `python scripts/check.py --full`：全量通过（轻检查 + 矩阵门禁 + `cargo test --workspace --locked` + wasm 编译门禁 + 扩展测试/构建/真桥联调；顺带补齐上一提交遗漏的英文词条「切反色底」，并移除 `ai_ref` 对非 wasm 依赖 chrono 的引用，使全量门禁恢复全绿）。
- Rust 探针：`cargo check --profile quick --locked -p fullfold-app --features devtools` 与默认特性 `cargo check --profile quick --locked -p fullfold-app` 均通过。
- 扩展测试：`matrixFaults.test.ts` 2 项通过（HTML 错误页/403/零字节/超限图片全部记 failed 不误报成功；超大视频元数据本地拒绝）；既有 `dragSaveStuck`/`backgroundStuckResponse`/`bridgeTimeout`/`snapshotMedia` 21 项通过。
- 打包验真：`python scripts/artifact_verify.py --self-test` 16 项通过；`bash -n scripts/build_app.sh scripts/package_release.sh` 通过。
- 线上验真：`python scripts/release_online_verify.py --self-test` 29 项离线用例通过（不联网）。

### 尚需平台/外部环境的验证点

- **macOS 夜间闭环**：用 `--gui --binary <debug fullfold> --strict` 跑矩阵 1/2/3 真机场景（焦点回流中英文输入、视频中段菜单/标注/滚动、8×9 几何与截图、iCloud 详情）；当前无 macOS 机器，相关项在报告中明确 skipped。
- **隔离 Windows VM / Sandbox**：在 VM 内构建 debug 二进制并传 `--allow-focus-steal --gui` 复跑矩阵 1/2/3 真机项；本机为避免抢焦点未执行。
- **真实站点在线核对**：需在 `extension/test/capture-quality/authorized-samples.json` 启用授权样本并使用外部浏览器/网络环境，通过 `extension/test/capture-quality/run-live-urls.mjs` 执行（`matrix.py --matrix 4 --online` 仅保留授权接口，联网样本仍显式 skip，不假绿）。
- **发版后线上验真**：发布完成后执行 `python scripts/release_online_verify.py --tag <tag> --online --require-extension --check-repo-sync`（可选 `--deep-checksum` 下载完整资产核对 SHA-256）；离线自测不联网。当前仓库 `website/index.html` 桌面下载直链仍为 v0.1.7 快照（`release/version-assets.json` 已登记为 scan_ignore），发版后或同步官网后该离线检查才会通过；`--check-repo-sync` 会把这类版本漂移明确报出。

## Phase 1 背景与构建（仅开发/测试）

`gpui-driver` 与 `devtools` 是 `crates/app/Cargo.toml` 的非默认特性；release 构建不启用，由 `scripts/release_features.py` 强拦。debug 真机运行时使用：

```bash
cargo build -p fullfold-app --features devtools,gpui-driver --locked
python tools/harness/run.py --scenario tools/harness/scenarios/core-01-focus-return.txt \
  --library <干净示例库> --out <仓库外证据目录> \
  --devtools "space=gallery" --allow-focus-steal
```

`crates/app/src/devtools/state.rs` 的状态探针含 `rects`（`sidebar_title`、`reader_tools.*`、`inspector_toggle`、`reader_anno_panel`、`settings_*` 等）、`named_rects`、`inline_video`、`video_tasks.playback`、`context_menu`、`anno_open`、`popup`、`filter_picker`、`settings_open`/`settings_tab`、`quiet_gallery`、`search`/`reader_find`/`reader_annotation` 及 Phase 2 新增 `matrix` 段（缓存 `evictions_total`/`protected_evictions_total`、滚动 `list_top`/`list_pending_restore`/`quiet_top`、焦点与输入文本现场）。devtools 命令文件支持 `space=`、`open=`、`view=`、`anno=open|close`、`inspector=`、`theme=`、`window=WxH`、`popup=filter|close`、`settings=storage|close`、`video_play`、`video_menu`、`preview=`、`dialog=newfolder`、`find=` 等。

`run.py` 的隔离规则、剧本协议与 `--library`/`--binary`/`--out`/`--devtools`/`--driver-size`/`--timeout`/`--allow-focus-steal`/`--keep-work` 选项见 Phase 1 说明，保持不变；Phase 1 验证结论（Windows 会抢前台、指针不移动、无离屏截图、必须在独立 VM/Sandbox 跑真机）仍适用。
