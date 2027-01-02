# 参与 Fullfold 开发

> 代码规范与架构分层见 `AGENTS.md` 与 `docs/ARCHITECTURE.md`；本文件只保留环境、构建、门禁、打包与发版操作手册。

## 1. 环境要求

| 依赖 | 版本 | 说明 |
|---|---|---|
| Rust | 1.100.1 | 由 `rust-toolchain.toml` 固定，`rustup` 自动安装 |
| Node.js | 20.19+ / 22.12+（CI 用 22） | 构建与测试 `extension/` 时需要（Vite 8 引擎要求） |
| Python | 3.8+ | 门禁脚本仅用标准库；`smoke_gui.py` / `build_showcase.py` 需 Pillow |

- **Windows**：VS C++ 生成工具（MSVC）；打安装器另需 Inno Setup 6（`ISCC.exe`）。
- **macOS**：Xcode Command Line Tools（`xcode-select --install`）。
- **Linux**：安装 GPUI 依赖（与 `.github/workflows/ci.yml` 一致）：
  `sudo apt-get install -y pkg-config libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev libfreetype6-dev libwayland-dev libx11-xcb-dev libvulkan-dev libssl-dev`

## 2. 构建、运行与日常验证

```sh
# 桌面代码检查、界面预览与定向单测
cargo check --profile quick --locked -p fullfold-app
cargo run   --profile quick --locked -p fullfold-app --bin fullfold
cargo test  --profile quick --locked -p fullfold-app --lib

# 浏览器扩展
cd extension && npm ci && npm test && npm run build
```

- **按改动选目标**。只查编译错误用 `cargo check`，看窗口效果用上面的桌面预览命令。CLI 改动单独构建或测试 `fullfold-cli`。所有 Cargo 命令沿用固定工具链并带 `--locked`。升级依赖时单独提交 `Cargo.lock` 并同步 `THIRD_PARTY.md`。
- **三档自检 + 按需测试入口**（`scripts/check.py`）：
  - `python3 scripts/check.py --dev`：日常几十秒快检——全套轻检查（卫生门禁+自测、分层门禁+自测、变更影响面规则自测、发版特性白名单+自测、样本库校验、载荷/版本/许可/发版规则与成品规则自测）+ 按 git diff 影响范围的 `cargo check --profile quick --locked -p <受影响 crate>`（扩展变更跑 `npm test`）。`--fast` 是 `--dev` 的兼容别名。
  - `python3 scripts/check.py`：推送前检查（默认档，约 1～2 分钟）——同一套轻检查 + 受影响 crate 及其反向依赖的 `cargo check --profile quick --locked --all-targets`（扩展变更跑 `npm test` + `npm run build`）；工作区干净且相对基线无差异时给出提示，仅跑轻检查。变更影响面在 GitHub Actions push 用事件 `before` 到当前 SHA、PR 用事件 `pull_request.base.sha` 到当前 SHA（`ci.yml` 的 quick checkout 设 `fetch-depth: 0` 以拿到基准；浅克隆缺少基准、零 SHA 或事件缺失直接报错）；本地默认取 `origin/main` 的 merge-base（没有时退回 `main`），并合并未提交改动与未跟踪文件；也可用 `--base <引用>` 显式指定基线，基线不可解析时直接报错而非假绿。
  - `python3 scripts/check.py --tests`：需求完成时按改动文件运行受影响 Rust crate 的 `cargo test --no-fail-fast --profile quick --locked -p <受影响 crate>`（涉及 `fullfold-app` 时先构建 `fullfold-cli` 前置），扩展源码变更时运行 `npm test`；仅文档/脚本等非代码改动不编译、不跑测试；本地干净工作区且基线==HEAD 时不会把“无测试”当通过，会提示需 `--base <更早提交>` 并退出 2。
  - `python3 scripts/check.py --premerge`：合入前运行本机完整 Rust 单测——先构建 `fullfold-cli` 前置二进制，再在临时隔离的 `HOME`/`APPDATA`/`LOCALAPPDATA`/库/日志/临时目录中执行 `cargo test --no-fail-fast --workspace --profile quick --locked`；不跑扩展或矩阵，也不改变日常推送档。
  - `python3 scripts/check.py --full`：桌面与扩展发版前全量校验，包含轻检查、workspace Rust 测试、扩展测试/构建/真桥联调和已有成品自检。
  - `python3 scripts/check.py --web-demo`：独立检查网页演示的 wasm 编译，用于更新演示。
  - 兼容参数：`--install`（缺 `node_modules` 时先 `npm ci`）、`--skip-extension`（跳过扩展步骤）。
- **桌面预览用 `quick`**。应用代码轻度优化并开启增量编译，依赖保留完整优化。同一工作区尽量复用相同的编译档、目标和功能开关，保留本地增量缓存。
- **开发环境隔离**。`quick` 预览以 **Fullfold Dev** 身份运行（标题 `[DEV]`、独立 `fullfold-dev` 配置和日志、桥端口 `47810–47819`、关闭自动更新）。需要验证完整应用包时用 §5 的打包脚本。GitHub 的正式发布流程使用 `dist`。
- **扩展开发版与正式版隔离**。`npm run build` 等同 `npm run build:dev`，产出开发版并刷新 `extension/dist-dev/`：清单名称为「Fullfold捕获（开发版）」/「Fullfold Capture (Dev)」、使用 `extension/config/dev-icons/`、写入固定开发公钥（独立扩展 ID，可与正式版并存）和带内容指纹的 `version_name`。`npm run build:release` 产出无开发标记的正式版并刷新 `extension/dist-release/`，仅由 `scripts/package_release.sh --only-ext` 在正式发版时调用。日常开发保持 `manifest.json` / `package.json` / `package-lock.json` 不升号；只有明确正式发版才 patch +1。`extension/dist-dev/` 与 `extension/dist-release/` 是本地对照快照，已被忽略且禁止入库。
- **日常验证按改动范围执行**（编译 + 相关测试 + 必要的真样本或 `shared-mock/` 核验），不跑全量 `--full`；需求完成用 `--tests`，合入前在本机跑一次 `--premerge` 完整 Rust 单测。`.github/workflows/ci.yml` 分层：`push`/`pull_request` 保留轻量快检（`scripts/check.py --dev`，几十秒级），并固定运行稳定必过 job `Linux compile check`（无路径过滤/软跳过，真实 `cargo check --profile quick --locked --workspace --all-targets`）；夜间 `schedule` 与合入前/发布前手动 `workflow_dispatch` 跑全量（`scripts/check.py --full --matrix-ci-safe` 覆盖轻检查、CI-safe 矩阵、workspace 全量测试与扩展测试/构建/真桥联调，另有三端 Rust 矩阵；真机 GUI 矩阵按平台能力显式 skip/partial）；手动 `workflow_dispatch` 开启 `run_windows_strict_matrix=true` 时同次运行还执行严格 Windows 真机矩阵，同时 `Linux candidate build (x86_64)` 与 `Linux candidate clean cold start` 作为独立无依赖并行 job 构建候选 Linux dist 原包一次并在干净容器验证冷启动/重启，产出候选 manifest（仅在显式传 `candidate_tag` 时运行；普通手动 CI/PR/tag 中候选 job 为 skipped，不构建候选 dist）。发版预检直接复用同仓库、同一提交上的一次成功 `ci.yml` 记录（Full gates、三端 Rust 与严格 Windows 矩阵必须同属该次运行的最新 attempt，兼容局部重试；常规 nightly/非严格 dispatch/quick 稍后成功不作废已有完整成功但不能单独作证；外仓 fork PR 与无关 PR 不作证也不误拦；较新的可信失败/未完、跳过、quick-only、跨运行聚合与 API 异常仍拒绝）；`release.yml` 对同 SHA 主线临时进行中的 push 快检限时复查，超时/失败/API 异常仍拒绝，不再重复执行全量 CI 或矩阵；Linux 发布环节只校验并取用同一次候选运行的原包，不编译。
- Windows 若 `%TEMP%` 含空格，`scripts/check.py` 会自动为子进程切换无空格临时目录；手工验证须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向临时隔离目录。

## 3. 门禁脚本与提交钩子

```sh
python3 scripts/check.py --dev             # 日常快检（--fast 为兼容别名）
python3 scripts/check.py                   # 推送前：只验变更影响面 + 轻检查
python3 scripts/check.py --tests           # 需求完成：按改动运行受影响 Rust/扩展测试
python3 scripts/check.py --premerge        # 合入前：隔离环境运行本机完整 Rust 单测
python3 scripts/check.py --full            # 发版前全量校验
python3 scripts/check.py --skip-extension  # 跳过扩展测试与构建
python3 scripts/release_ci_gate.py --tag vx.y.z  # 发版前校验待打标签提交的完整 CI
python3 scripts/release_candidate.py --self-test  # 候选原包门禁/干净冷启动/正反例与发布预演自测
python3 scripts/layers.py                  # 秒级分层依赖门禁（--self-test 跑正反用例）
python3 scripts/release_features.py        # 发版特性白名单：禁 gpui-driver/devtools/--all-features，全部 --locked
python3 scripts/release_verify.py --self-test  # 发版成品自检规则；成品校验用法见 docs/RELEASE.md
python3 scripts/shared_mock.py --check     # 仓库内置 shared-mock 轻样本库校验/物化/重建
```

| 脚本 | 职责 |
|---|---|
| `scripts/hygiene.py` | 隐私/密钥/禁入路径/GPUI 圆角/结构防膨胀棘轮（R1–R5）/UI 交互契约（R6–R9，`hygiene_ratchet.json`）/`AGENTS.md`==`CLAUDE.md`/tag 校验；`--staged` 扫暂存区，`--self-test` 跑规则自测 |
| `scripts/layers.py` | 分层依赖门禁：`core` 不依赖 UI/上层、`bridge`/`cli` 只依赖 `core`、`web` 只复用 `app/core`、`ui/**` 不绕开 `Backend`/`bg` 直接写盘/起进程/持久化设置；历史例外登记在 `scripts/layers_ratchet.json`，只降不涨 |
| `scripts/release_features.py` | 发版特性白名单：`crates/app/Cargo.toml` 的 `default` 不含 `gpui-driver`/debug 测试特性；发布流水线与打包脚本禁用 `--all-features`/`--features` 且 Cargo 命令必须 `--locked` |
| `scripts/release_verify.py` | 发版成品自检：最终二进制包含关键线上地址（反馈/更新/遥测/官网/Releases，源码为单一真相源）、发版说明非空含 tag、资产命名/数量与 `SHA256SUMS.txt` 一致；支持本机平台默认校验与 `--partial` 打包阶段校验 |
| `scripts/shared_mock.py` | `shared-mock/` 100% 合成中英文轻样本库的 `--check`/`--materialize`/`--regenerate`（重建需 Pillow） |
| `scripts/payload_limits.py` | 真桥 / 核心库 / 扩展 / 测试假桥的 **5 组**载荷限额与端口/协议一致性校验 |
| `scripts/extension_version.py` | 扩展版本门禁：核对 `manifest.json` / `package.json` / `package-lock.json` 与 `release/extension-version.json` 已发布基线；开发产物必须带 `version_name` 开发后缀（含产物内容短指纹）、正式产物无开发标记，禁止跳号（`--self-test` 含正反例，`--check-dist/--check-zip` 供打包脚本校验产物） |
| `scripts/version_assets.py` | `release/version-assets.json` 全量核对（5 个工作区包、安装器、双份 README、官网直链、内置亮点）；`--set x.y.z` 一键同步 |
| `scripts/licences.py` | 由 `Cargo.lock` 与 `extension/package-lock.json` 生成或 `--check` 校验 `THIRD_PARTY.md` |
| `scripts/release_checklist.py` | 按 git diff 生成 T0/T1/T2 风险分级和双端真机检查单，供按需验收 |
| `scripts/macos_release_gate.py` | macOS SDK ≥ 26 与产物 `minos == 13.0` 门禁；`--self-test` 校验 CI/打包接线 |
| `scripts/check.py` | 三档串联入口：轻检查（hygiene/自测、layers、release_features、shared_mock、技能自测、载荷、扩展版本、版本资产、许可、发版清单、macOS 门禁、release_verify/release_ci_gate/artifact_verify/release_online_verify/release_merge/release_publish 自测）+ 按档位执行受影响 crate 快检 / 推送前影响面 / `--tests` 定向测试 / `--premerge` 本机完整 Rust 单测 / `--full` 全量测试（夜间 CI 可加 `--matrix-ci-safe` 让矩阵按 CI-safe 非严格运行）+ wasm 门禁 + 扩展三步 + 本机 dist 成品自检 |
| `scripts/release_ci_gate.py` | 发版前可信 CI 证据校验：只读查询同仓库同 SHA 的 `ci.yml` 记录，要求最新相关运行的最新 attempt 同次包含 Full gates、三端 Rust 与严格 Windows 矩阵全部成功（兼容局部重试）；拒绝跨运行聚合、错版、失败、仍在跑、跳过、不同仓库/SHA、quick-only 与 API 异常（`--self-test` 离线正反自测；并校验 workflow 接线含稳定 PR job/候选 job/release 不得编译） |
| `scripts/release_candidate.py` | 发布候选原包短校验与干净验证：直接复用 `release_ci_gate` 选定的同仓同 SHA 可信 `ci.yml` run/attempt，校验同一运行的 `release-candidate-manifest` 与候选 build/verify job（完整提交/目标版本/架构/原包 SHA-256/来源/验证记录与 artifact 未过期），下载校验候选原包并拒绝缺包/错 SHA/错版本/过期/篡改/错来源/必要检查失败或缺失；`verify-package` 在隔离环境验证原包 CLI/核心库/Xvfb 冷启动窗口/重启；`write-manifest` 生成候选 manifest；`--self-test` 覆盖正反例与发布预演（原包最终 SHA 一致、release 无编译） |
| `scripts/release_merge.py` | 三端产物合并校验：逐端核对预期资产与 `SHA256SUMS.txt` 片段并验哈希，重算总 `SHA256SUMS.txt` 后按 `release_verify` 规则复核；`--expect-linux-sha256` 锁定候选原包；缺平台/缺资产/哈希、候选 SHA 或 tag 不匹配时非零退出且不覆盖已有输出（`--self-test` 离线合成自测） |
| `scripts/release_publish.py` | 本机直发编排：发版前门禁（含 `release_online_verify.py --check-repo-sync`、`release_candidate.py gate --verify-linux-file` 同一候选原包校验与三端 `release_verify.py`）→ 草稿创建/续传 → 远端资产清单与 `SHA256SUMS.txt` 核对 → 公开 → 发布后 `release_online_verify.py --online`；拒绝覆盖已公开 Release（`--dry-run` / `--draft-only` / `--self-test`） |
| `scripts/smoke_gui.py` | 真窗口 GUI 冒烟与截图（macOS / Windows，需解锁交互桌面；严禁在用户操作桌面时循环弹窗） |

启用提交前钩子：`git config core.hooksPath scripts/hooks`（关闭：`git config --unset core.hooksPath`）。

## 4. 跨 Worktree 编译加速（sccache）

多 worktree 并行时推荐配置 `sccache` 共享 rustc 编译缓存（切勿共享 `CARGO_TARGET_DIR`，以免锁竞争与产物互相覆盖）：

```sh
brew install sccache                # macOS（Windows: winget install Mozilla.sccache）
```

在 `~/.cargo/config.toml` 添加：

```toml
[build]
rustc-wrapper = "sccache"
```

安装路径或用户名含空格时改为正斜杠绝对路径，并用 `SCCACHE_DIR=C:/sccache-cache` 避开空格；用 `sccache --show-stats` 查命中率。

评估提速时，在同一平台和预热缓存下反复做同一处界面改动，分别记录构建耗时与窗口显示新效果所需的时间。先比较 `quick` 的默认调试信息与仅保留行号的配置。Windows 若主要慢在最后生成可执行文件，再单独对比 `lld-link`。Subsecond 在隔离开发环境试验，以真实窗口更新并保留滚动和选中状态为准。

## 5. 双端打包

- **macOS 开发版**：`./scripts/build_app.sh`（产出 `Fullfold Dev.app`，`--install` 装入 `/Applications` 且不覆盖正式版）。
- **扩展开发预览 zip**。运行 `./scripts/package_extension_dev.sh`，在 `dist/extension-dev/` 生成带开发后缀和内容指纹的 zip 与同名 `.sha256`。包内显示版本与包名一致。无 git 时保留内容指纹。`--skip-build` 复用 `extension/dist`，源码版本须等于已发布基线。
- **macOS 正式 dmg 与扩展 zip（显式分离入口，二选一）**：
  ```sh
  ./scripts/package_release.sh v0.0.2 --only-app --expected-commit <候选完整 SHA>
  ./scripts/package_release.sh v0.0.2 --only-app --target x86_64-apple-darwin --expected-commit <候选完整 SHA>
  ./scripts/package_release.sh v0.0.2 --only-ext
  ```
  脚本始终核对目标 tag 与当前提交 `Cargo.toml` 版本一致；正式 `--only-app` 必须显式传 `--expected-commit <完整 40 位候选 SHA>`，并核对 HEAD 与该提交一致、无已跟踪改动，同时禁止 `--only-app --skip-build`（无法证明旧二进制来自候选提交）；开发便携包走 `build_app.sh`，Trial 与 `--only-ext --skip-build` 保留。当前为 ad-hoc 签名未公证，首次打开按 README 的 `xattr -cr /Applications/Fullfold.app` 放行。`--only-app` 只打桌面端。`--only-ext` 只打正式扩展 zip，源码版本须比 `release/extension-version.json` 登记的已发布版本高一个补丁号。包内 `manifest.version` 使用扩展自己的版本且无开发标记，zip 内清单与 `extension/dist` 一致。文件名沿用桌面版本标签（`fullfold-extension-chromium-v<桌面版本>.zip`）。
- **Windows 正式安装器 + 便携 zip（需 Inno Setup 6）**：
  ```powershell
  pwsh -File scripts/package_windows.ps1 -Tag v0.0.2 -Profile dist -ExpectedCommit <候选完整 SHA>
  pwsh -File scripts/test_windows_installer.ps1 -Installer dist/v0.0.2/Fullfold-v0.0.2-windows-x64-setup.exe -SkipGuiLaunch
  ```
  正式发布必须显式传 `-ExpectedCommit <完整 40 位候选 SHA>`，脚本核对目标 tag 与 `Cargo.toml` 版本一致、HEAD 与该提交一致且无已跟踪改动；正式路径禁止 `-SkipBuild`（无法证明现有二进制来自候选提交），必须重新构建；Trial 入口保留且同样禁止 `-SkipBuild`。安装器默认免管理员安装到 `%LOCALAPPDATA%\Programs\Fullfold`，卸载不删图库；未代码签名会有 SmartScreen 提示。脚本同时写出该端 `SHA256SUMS.txt` 片段（覆盖 `setup.exe` 与便携 zip），供本机直发前的三端合并校验使用。

## 6. 正式发版

收到明确的「发版」指令后，按长期规范（自 v0.1.9 起）「本机双机直编直发 + Linux 候选云端单次打包」发到 GitHub Releases：macOS dmg 在 Mac 本机编打，Windows 安装器/zip 在 Windows 本机编打，Linux 正式包只在候选阶段由 GitHub Ubuntu 云端构建一次并验证，本机合并校验同一候选原包后直发。

1. **同步版本和文案**。用 `python3 scripts/version_assets.py --set x.y.z` 同步桌面版本、安装器、发布配置、官网直链与 `release.yml` dispatch 默认 tag。按[版本更新记录模板](docs/RELEASE-NOTES.md)补齐应用内更新文案（保留版本历史），并把双语 README 更新区替换为最新一版的 4～6 条极简一句话与一行 Releases 历史链接（不保留旧版本流水账或三层分类嵌套），同时准备一份含 `vx.y.z` 的双语 Release 正文 Markdown。发版前运行 `python3 scripts/release_online_verify.py --tag vx.y.z --check-repo-sync` 确认官网/README 已同步。
2. **确定扩展版本**。扩展与技能包独立编号。仅当本次包含扩展发布时，同步将 `extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 的版本提升到 `release/extension-version.json` 中已发布基线的下一个补丁号。只发桌面端时，扩展沿用已发布基线，工作流跳过扩展打包。
3. **候选原包与完整 CI 并行构建，并推送正式标签**。在候选提交上手动触发 `ci.yml`（分支可触发，无需先合入/无正式新标签：`gh workflow run ci.yml --ref <候选分支> -f run_windows_strict_matrix=true -f candidate_tag=vx.y.z`），同一次运行并行完成 Full gates、三端 Rust、严格 Windows 矩阵（最新 attempt 全部成功，可局部重试；quick-only、跨运行聚合、跳过/失败/运行中均不算；常规 nightly/非严格 dispatch/quick 稍后成功不作废已有完整成功但不能单独作证）以及 `Linux candidate build (x86_64)` 一次构建与 `Linux candidate clean cold start` 干净容器原包验证，产出 `release-candidate-linux` 与 `release-candidate-manifest`。编排侧先快进 main 核实新增 push 快检成功再打 tag；用 `python3 scripts/release_ci_gate.py --tag vx.y.z` 与 `python3 scripts/release_candidate.py gate --tag vx.y.z --commit vx.y.z --verify-linux-file dist/vx.y.z/Fullfold-vx.y.z-linux-x86_64.tar.gz` 校验（只查询不触发任务），也可先跑 `python3 scripts/release_candidate.py --self-test` 预演。随后在 `chore(release): v<版本>` 提交上打 `v<版本>` 标签并推送。`.github/workflows/release.yml` 只校验可信 CI 证据、候选原包/干净验证 manifest 与卫生/分层/发版特性白名单、`release_online_verify.py --check-repo-sync` 等发布专用预检，Linux job 不再编译，只取用同一候选原包上传 `release-linux`；扩展升号时仍按独立入口上传 `release-extension`；不再重复执行 `ci.yml` 全量或已覆盖矩阵，也不云端编打 macOS/Windows、不创建 Release。缺候选包/错 SHA/错版本/过期/篡改/错来源/验证不符一律阻断，无重编回退。用 `gh run download <run-id> -n release-linux -D exchange/vx.y.z/linux`（扩展发版加 `-n release-extension -D exchange/vx.y.z/extension`）取回带 `SHA256SUMS.txt` 片段的产物。
4. **双机本机编打并交换产物**。Mac 执行 `./scripts/package_release.sh vx.y.z --only-app --profile dist --expected-commit <完整候选 SHA>` 与 `--target x86_64-apple-darwin --expected-commit <完整候选 SHA>`；Windows 执行 `pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile dist -ExpectedCommit <完整候选 SHA>` 与 `test_windows_installer.ps1`。正式桌面路径必须显式传同 SHA 且禁止 `--skip-build` / `-SkipBuild`，不能复用旧二进制重包；开发便携 `build_app.sh`、Trial 与 `--only-ext --skip-build` 不受影响。按 [docs/RELEASE.md](docs/RELEASE.md) 第 3 节的 `exchange/vx.y.z/{macos,windows,linux,extension}/` 目录约定汇总，每端保留自己的资产与 `SHA256SUMS.txt` 片段。
5. **合并校验并直发**。运行 `python3 scripts/release_merge.py --tag vx.y.z --source windows=... --source macos=... --source linux=... [--source extension=...] [--require-extension] --expect-linux-sha256 <候选 manifest 的 Linux 原包 SHA-256> --out dist/vx.y.z --notes-file <发版说明.md>` 重算总 `SHA256SUMS.txt` 并按 `release_verify.py` 规则复核；Mac/Windows 本机打包显式传 `--expected-commit` / `-ExpectedCommit` 绑定候选提交（脚本另核对 tag 与 Cargo.toml 同版及工作区无已跟踪改动）；再运行 `python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z --notes-file <发版说明.md> [--require-extension]`：脚本会跑齐发版前门禁（含在线同步预检、`release_ci_gate.py` 校验标签提交完整 CI、`release_candidate.py gate --verify-linux-file` 校验同一候选原包与来源/干净验证、`release_verify.py` 完整成品校验）、先建草稿并核对远端资产清单、远端资产 `digest`（Linux 原包必须与本地/候选 SHA-256 一致）与 `SHA256SUMS.txt`、再公开并执行 `release_online_verify.py --online --check-repo-sync`；任一步失败非零退出且不发布半成品。无正式标签/草稿的只读预演用同一入口 `release_publish.py --dry-run --commit <完整 40 位候选 SHA>`（`--commit` 仅允许 `--dry-run`，正式发布会拒绝），不调用 `gh`、不创建标签/草稿、不重跑 Linux 编译。详细命令、草稿核对、主线必过检查设置拟稿与回滚见 [docs/RELEASE.md](docs/RELEASE.md)。
6. **完成发布收尾与记录（强制）**。确认公开 Release、应有的下载包和校验文件已上线，并完成两项收尾：**部署 `website/` 到 Cloudflare Pages 并核对线上 `https://fullfold.xyz/` 已是新版本**；**刷新并核对 `https://api.fullfold.xyz/v1/latest.json` 的 `tag_name` 为新版本且 `X-Fullfold-Cache` 非 `STALE`**（若 `STALE`，用 `PUT /v1/latest.json` 手动刷新或修复 Worker 上游配置）。最后运行 `python3 scripts/release_online_verify.py --tag vx.y.z --online --check-repo-sync` 实测线上官网与更新中转通过后才算发版完成。将更新文案写入 Release；扩展随包发布后核对包内版本并更新 `release/extension-version.json` 的 `published_version`。商店等独立资产见 [仓库外发版资产清单](docs/RELEASE-ASSETS.md)。

单独的本地 `scripts/check.py --full`、`scripts/release_checklist.py` 和人工真机验收只在明确要求时执行。需要验收时，按改动范围生成检查单，并用临时配置和样本库（可物化 `shared-mock/`）记录结果。

## 7. 公开仓库与提交约定

- 禁止提交密钥/证书（`.env*`、`*.key`/`*.pem`/`*.p12`）、个人本机路径、私人协作链接、真实用户数据、截图日志与过程草稿（`reports/`、`docs/CONTRACT-*`、`docs/PLAN-*`、`docs/reference/`、`docs/evidence-*`、`fullfold-evidence/`）。
- 依赖变更同步运行 `python3 scripts/licences.py` 更新 `THIRD_PARTY.md`；修改 `AGENTS.md` 必须逐字节同步 `CLAUDE.md`。
- `shared-mock/` 只允许 100% 合成脱敏数据；仅其手写元数据 `shared-mock/.fullfold/library.json` 经白名单入库，派生索引/缓存/锁文件仍禁止入库。分层历史例外只在 `scripts/layers_ratchet.json` 中按“路径:规则”只降不涨。
- 提交信息用简短祈使句（`feat:` / `fix:` / `docs:` / `refactor:` / `perf:` / `chore:`），一次提交只做一件事。

## 8. Review 检查单（跨平台）

代码复核不能只验证本机 macOS 能跑；测试代码与打包脚本同样按三端审查：

- **平台能力分支**：改动若涉及 `cfg(target_os = ...)` / `cfg!(...)` / `video_webview_supported()` 等平台判断，检查测试是否错误假定所有平台走同一分支；Linux/Windows 不支持的路径应断言明确拒绝，支持平台再断言完整流程。
- **路径语义**：Windows `std::fs::canonicalize` 可能返回 `\\?\` verbatim 前缀，比较前用项目现有归一化（如 `strip_verbatim_path`）处理两侧；不要手写 `/`、盘符或大小写假设，路径构造统一走 `PathBuf`。
- **打包与系统命令**：审查 `hdiutil` / `codesign` / PowerShell / Inno Setup 等平台命令的卷名、目标路径、并发调用、残留与重试；同一 runner 连续打多个架构/产物时避免复用同名卷或临时路径。
- **验证证据**：本机定向测试只能证明当前平台；涉及三端条件编译、路径或打包脚本的改动，交付或用发布流水线的三端结果作为证据，或在交付说明中明确标注「未在三端验证」。
