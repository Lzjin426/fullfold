# Fullfold 无焦点 GUI 测试脚手架（Phase 1）

对标 Quiet 四层本地自动化验证体系的**第一层最小落地**：给 debug 版 `fullfold` 打开
gpui-kit 进程内 `driver`，用纯文本剧本通过 stdin 驱动真实窗口并收集每步 JSON 应答。
**Phase 1 只交付特性开关、30 分钟 Spike 结论与最小脚手架**；固定测试时钟、逐像素
`compare.py`、6 条回归剧本与性能套件分别留待 Phase 2 / Phase 3。

## 文件布局

| 路径 | 作用 |
|---|---|
| `tools/harness/run.py` | 剧本解析、干跑展开、隔离库复制、环境隔离、stdin 驱动与报告落盘 |
| `tools/harness/scenarios/smoke.txt` | 最小冒烟剧本（窗口查询 → 缩放 → 截图 → 点击滚轮 → 指针采样 → 退出） |
| `tools/harness/tests/test_harness.py` | 纯 Python 自测（不启动 GUI） |
| `shared-mock/`（仓库根） | 内置共享轻样本库；存在时 `run.py` 自动优先使用，缺失时回退自动生成的极小临时库 |

## 构建（仅开发 / 测试）

`crates/app/Cargo.toml` 新增非默认特性：

```toml
gpui-driver = ["gpui-kit/driver"]
```

它不在 `default = []` 中，且 `gpui-kit` 的 `driver` 只在 **同时满足** `driver` feature、
debug 构建（`debug_assertions`）与 `GPUI_KIT_DRIVER=stdin|socket:<path>` 时启动，
release 构建会直接忽略该环境变量。

```bash
cargo check -p fullfold-app --features gpui-driver --locked
cargo check -p fullfold-app --locked            # 默认 features 不受影响
cargo build -p fullfold-app --features devtools,gpui-driver --locked
```

说明：`gpui-kit/driver` 会启用 gpui-kit 的 `test-support`，因此 `Cargo.lock` 需要新增
一批测试依赖条目（criterion / proptest / perf-event2 等，新增 49 个包，无既有依赖版本
变化）。这些包只在开启 `gpui-driver` 时进入编译图，默认与发布构建不会编译它们。

## 用法

```bash
# 纯 Python 自测（Windows 宿主可直接跑）
python tools/harness/run.py --self-test

# 只展开剧本干跑，不创建目录、不启动 GUI
python tools/harness/run.py --plan tools/harness/scenarios/smoke.txt

# 真实运行（macOS；或 VM 内的 Windows / Linux）
python tools/harness/run.py --scenario tools/harness/scenarios/smoke.txt \
  --library <干净示例库> --out <仓库外证据目录> \
  --devtools "space=gallery;open=first"

# 在独立 Windows VM / Windows Sandbox 内显式允许前台窗口
python tools/harness/run.py --scenario tools/harness/scenarios/smoke.txt \
  --allow-focus-steal --out <仓库外证据目录>
```

常用选项：

| 选项 | 说明 |
|---|---|
| `--library <path>` | 指定干净示例库源目录（只复制到临时目录，绝不写回源目录） |
| `--binary <path>` | debug 版 `fullfold` 路径；缺省读 `CARGO_TARGET_DIR` 或 `cargo metadata` 的 target 目录 |
| `--out <dir>` | 截图、`report.json` 输出目录；缺省 `<系统临时目录>/fullfold-harness/reports/<UTC>-<剧本名>` |
| `--devtools <spec>` | 传入 `FULLFOLD_DEVTOOLS`（需 `devtools` 特性） |
| `--driver-size WxH` | `GPUI_KIT_DRIVER_SIZE`，默认 `1000x720` |
| `--timeout <秒>` | 单步等待 JSON 应答的超时，默认 20 秒 |
| `--allow-focus-steal` | 允许在无后台免焦点平台（Windows / Linux，通常为 VM 内）启动真实窗口 |
| `--keep-work` | 保留隔离工作目录便于排查；默认结束即清理 |
| `--quiet` | 不打印 `start` / `report` 事件行 |

## 剧本协议

逐行命令，空行与 `#` 开头为注释；每步打印一行 JSON 记录并写入 `report.json`。
未覆盖的命令输出为非 0 退出码；截图在无离屏渲染的平台上返回 `ok:false` 但不会中止后续步骤。

脚手架层命令：

| 命令 | 说明 |
|---|---|
| `shot [name]` | 解析为 `screenshot <out>/<name>.png`；省略名称时自动 `shot-01.png`。`out` 含空白、单/双引号时按 gpui-kit driver 的 tokenize 规则用双引号包裹并转义 `\` 与 `"`；含换行等控制字符的路径在干跑与真实启动前直接拒绝 |
| `wheel DX DY` | 用最近一次 `click` / `move` 应答中的坐标发送 `scroll X Y DX DY pixel` |
| `wheel DX DY at X Y` | 在指定窗口逻辑坐标滚动 |
| `wheel DX DY at <selector>` | 在元素（`id:` / `label:` / `role:`）处滚动 |
| `pointers [label]` | 只读采样系统指针与前台窗口（Windows：`GetCursorPos` / `GetForegroundWindow`；macOS：CoreGraphics + osascript） |
| `bench [label]` | 记录相对起点与上一步的耗时标记；正式性能门禁在 Phase 3 |

透传 gpui-kit driver 命令：`windows`、`resize W H`、`click <x y | selector>`、
`type [delay=ms] <text>`、`key <keys>`、`wait MS`、`frame [N]`、`appearance light|dark`、
`foreground on|off`、`find`、`move`、`down`、`up`、`drag`、`scroll`、`target`、
`record`、`screenshot`、`quit`。真实运行要求剧本包含 `quit` 或 `key cmd-q` / `key secondary-q`，
保证应用优雅退出；若进程需要被脚手架强制终止（`killed=true`）或退出码异常，报告写入
`failure` 且脚手架返回非 0。

注意：**不要设置 `FULLFOLD_PERF`**。它会让 `boot_perf` 把 `BOOT` / `OPENED` / `BRIDGE` /
`LIST` / `READY` / `FRAME_DT` 等日志写到 stdout，与驱动 JSON 应答交错；`run.py` 已主动
剔除该变量，并在读取应答时忽略非 JSON 日志行。开发版本身跳过自动更新检查。

## 隔离规则（硬红线）

- 每次真实运行在系统临时目录创建 `fullfold-harness-work-*` 工作区；
  `APPDATA`、`LOCALAPPDATA`、`HOME`、`USERPROFILE`、`XDG_*`、`TEMP`/`TMP`/`TMPDIR`、
  `FULLFOLD_LOG_DIR` 全部重定向到工作区内；继承的 `FULLFOLD_DEMO_LIB` /
  `FULLFOLD_DEVTOOLS` / `GPUI_KIT_DRIVER_FOREGROUND` / `FULLFOLD_QUIET_CLI` /
  `FULLFOLD_OBSIDIAN_CLI` / `FULLFOLD_STAGE_DIR` / `FULLFOLD_APPLE_SYNTHETIC_DIR` /
  `FULLFOLD_ENGINES_DIR` / `FULLFOLD_FEEDBACK_ENDPOINT` / `FULLFOLD_WEBVIEW_LOG`
  等敏感变量一律剔除，并显式设置 `FULLFOLD_QUIET_CLI=off`、`FULLFOLD_OBSIDIAN_CLI=off`
  以禁用宿主外部 CLI。
- 示例库来源优先级：`--library` > 仓库根 `shared-mock/` > 自动生成极小临时库
  （仅 `.fullfold/library.json`）。复制时排除 `bridge.json`（配对 token）、`index.db*`、
  `cache/`、`staging/`；源目录不被写入。
- 运行前 `assert_isolated_env` 校验所有路径都在工作区内、未设置 `FULLFOLD_PERF` /
  `FULLFOLD_STAGE_DIR` / `FULLFOLD_APPLE_SYNTHETIC_DIR` / `FULLFOLD_ENGINES_DIR` /
  `FULLFOLD_FEEDBACK_ENDPOINT` / `FULLFOLD_WEBVIEW_LOG`，且 `FULLFOLD_QUIET_CLI=off`、
  `FULLFOLD_OBSIDIAN_CLI=off`。
- 截图与报告默认写到系统临时目录，绝不进 git；`--out` 请指向仓库外目录。

## 平台边界

| 平台 | 后台无焦点 | 离屏截图 | driver 传输 | 结论 |
|---|---|---|---|---|
| macOS | 是（`NSApplicationActivationPolicyProhibited`） | 是（Metal） | stdin / socket | Phase 1 目标主路径；本机 Windows 尚未实测 |
| Linux | 否（driver 不切后台策略） | 是（WGPU / lavapipe） | stdin / socket | 需无头或可让出焦点环境，默认受 `--allow-focus-steal` 护栏 |
| Windows | 否 | 否（无离屏渲染器） | 仅 stdin | **必须在独立 VM / Windows Sandbox 内运行**；宿主机默认拒绝启动 |

`--allow-focus-steal` 未显式传入时，Windows / Linux 真实运行会以退出码 2 拒绝启动，
避免在用户桌面上弹窗抢焦点；`--plan` 干跑不受平台限制。

## Phase 1 当前验证到哪一步

已在本机（Windows 11 x64，Rust 1.100.1）完成：

1. `cargo check -p fullfold-app --features gpui-driver --locked` 通过；debug 构建
   `devtools,gpui-driver` 通过。
2. 一次有界、非循环的隔离 Spike（临时 `APPDATA`/`LOCALAPPDATA`/`HOME`/`USERPROFILE`、
   临时图库副本、`GPUI_KIT_DRIVER=stdin`、`GPUI_KIT_DRIVER_SIZE=1000x720`，依次发送
   `windows` / `resize 1080 800` / `windows` / `screenshot` / `click 620 400` / `wait 500` /
   `screenshot` / `quit`，90 秒硬超时）实测三项硬指标：
   - **前台应用**：发生变化。启动前宿主前台窗口 pid `11812`（空标题），启动后变为
     `Fullfold Dev [DEV]`（pid `34428`），退出后恢复 pid `11812`。Windows 会抢前台。
   - **系统指针**：未移动。启动前、每次命令后与退出后 `GetCursorPos` 均为
     `(1469, 601)`。
   - **离屏 PNG**：不可用。两份 `screenshot` 目标文件均未生成，符合 gpui-kit 文档
     “Windows 没有离屏渲染器”的结论。
   - 附带事实：应用日志正常写入隔离 `FULLFOLD_LOG_DIR` 并识别临时图库；
     `FULLFOLD_PERF=1` 会污染 stdout 行协议（已在脚手架中规避）。
   - 限制：首轮 Spike 采集脚本受上述日志噪声交错影响，未保留逐条 JSON 应答原文；
     进程以退出码 1 结束（驱动检测到至少一条命令 `ok:false`）。因此 Windows 上
     “`screenshot` 返回 `ok:false` 的原文”与真实 `click` 行为需在 Windows VM /
     Sandbox 复测确认，本报告不宣称 Windows 驱动完整链路已通过。
3. 脚手架自测：`python tools/harness/run.py --self-test` 35 项纯 Python 用例通过
   （含含空格/引号/反斜杠/中文 `out_dir` 的协议行编码往返与宿主环境隔离）；
   `python tools/harness/run.py --plan tools/harness/scenarios/smoke.txt` 干跑通过。

## 未验证项与下一步

- **macOS 真机**：在 Mac 上实跑同一剧本，核验前台应用未变、指针未动、离屏 PNG 完整；
  这是 Phase 1 硬门槛的剩余部分。
- **Windows VM / Sandbox**：验证 `devtools + gpui-driver` 在 guest 内可驱动真实交互，
  并核验 `screenshot` 的预期失败原文与 `click`/`resize` 行为。
- **Phase 2**：固定动效测试时钟、`compare.py` 逐像素差异、6 条核心回归剧本、仓库根
  `shared-mock/` 示例库（含图文剪藏/视频/多图/标注/浅深色偏好）与 57 个 rect 探针几何断言。
- **Phase 3**：`tools/perf/suite.py` + `baseline.json`（启动、滚动掉帧、内存回收）与夜间回归。

## 发布安全自查清单（须在后续批次接入门禁）

当前主控已核对，下列路径均**不会**启用 `gpui-driver`：

- `crates/app/Cargo.toml`：`default = []`，`gpui-driver` 仅是非默认特性；
- `.github/workflows/release.yml`：`cargo build --profile dist --locked -p fullfold-app -p fullfold-cli`，
  无 `--features` / `--all-features`；
- `scripts/package_release.sh`、`scripts/package_windows.ps1`、`scripts/build_app.sh`：
  同样只传显式包列表，无 `--all-features`；
- `.github/workflows/ci.yml`：未启用 `gpui-driver`；
- `scripts/build_web_demo.sh` 注释已明确禁止 `--all-features`。

后续批次建议在 `scripts/check.py` 或发版门禁中固化以下断言（本任务不改
`scripts/hygiene.py` 与 `scripts/check.py`）：

1. 静态：`crates/app/Cargo.toml` 的 `default` 不含 `gpui-driver`，打包/发版脚本不出现
   `--all-features`，app 构建不出现 `--features gpui-driver`。
2. 依赖图：默认特性下 `cargo tree -p fullfold-app -e features --locked` 不含
   `gpui-kit feature "driver"`（及 `test-support`）。
3. 运行时兜底：release 二进制即使带 `GPUI_KIT_DRIVER=stdin` 也不会进入 driver
   （gpui-kit 在非 `debug_assertions` 下直接忽略并打印提示）。

本地自查命令：

```bash
cargo tree -p fullfold-app -e features --locked | grep -i "gpui-kit feature \"driver\"" && echo BAD || echo OK
grep -rn -- "--all-features\|--features.*gpui-driver" scripts .github/workflows packaging || true
```
