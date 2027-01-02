# Fullfold 发版防翻车手册

> 面向执行发版的人与自动化流水线。版本资产登记见 `release/version-assets.json`，更新文案模板见 `docs/RELEASE-NOTES.md`，仓库外资产见 `docs/RELEASE-ASSETS.md`，磁盘格式见 `docs/FORMAT.md`。

## 0. 长期发版规范（自 v0.1.9 起）

- **macOS 安装包在 Mac 本机编打**：用 `scripts/package_release.sh --only-app` 产出 arm64 / x86_64 dmg（含 SDK ≥ 26、`minos == 13.0`、`artifact_verify.py`、`release_verify.py` 门禁）。
- **Windows 安装包在 Windows 本机编打**：用 `scripts/package_windows.ps1` 产出 `setup.exe`、便携 `zip` 与该端 `SHA256SUMS.txt` 片段。
- **Linux 包由 GitHub Ubuntu 候选阶段单次构建，发布只消费**：手动 `ci.yml` 的候选 job 构建并验证 Linux 原包与 manifest；`.github/workflows/release.yml` 只校验候选并取用同一原包（按需构建扩展）上传 artifact，不再编译 Linux、不再云端编打 macOS / Windows，也不再直接创建 GitHub Release。
- **本机合并直发**：三端 `dist/<tag>/` 产物片段经 `scripts/release_merge.py` 校验合并后，用 `scripts/release_publish.py` 跑齐发版前门禁、先上传草稿并核对远端资产清单与 `SHA256SUMS.txt`，再公开并做发布后线上验真。
- **一次授权、可续跑编排**：`scripts/release_orchestrator.py` 串联同 SHA 完整严格 CI 校验/按需触发、主线快进与标签、双机 SSH 打包与云端 artifact 并行取件、合并、草稿核对、明确 `--publish` 才公开、官网部署/更新中转刷新与线上验真；默认只演练，状态可断点续跑（见 §5）。
- **发布后收尾强制项**：部署 `website/` 到 Cloudflare Pages 并核对线上 `https://fullfold.xyz/` 已切到新版本；刷新并核对 `https://api.fullfold.xyz/v1/latest.json` 的 `tag_name` 为新版本且 `X-Fullfold-Cache` 非 `STALE`；最后由 `release_online_verify.py --online` 实际请求线上官网与更新中转验证通过，缺一不算发版完成。
- 日常 push/PR 保留快速分档 `Quick checks (dev)`（`scripts/check.py --dev`），并新增固定、无路径过滤/软跳过的稳定必过检查 `Linux compile check`（真实 Linux `cargo check --profile quick --locked --workspace --all-targets`）；夜间 `schedule` 与手动 `workflow_dispatch` 跑全量；发版预检的 CI 证据只读复用同仓库同 SHA 的 `ci.yml` 完整严格成功记录，不再调用 `ci.yml` 或重复跑矩阵（见 `CONTRIBUTING.md`）。
- **正式包提前构建（同一候选只构建一次）**：只在显式传入 `candidate_tag` 的手动候选运行 `ci.yml`（`-f run_windows_strict_matrix=true -f candidate_tag=<tag>`）执行候选构建；普通手动 CI、PR 与 tag 触发的普通 CI 中候选 job 为 skipped，不构建候选 dist。同一次运行的完整 CI 与候选 Linux dist 构建作为独立并行 job 执行；`Linux candidate build (x86_64)` 复用 `scripts/package_linux_release.sh` 与既有校验，`Linux candidate clean cold start` 在独立全新 Ubuntu 22.04 容器（`shell: bash`，含字体/X11/Xvfb/xauth/xwd 运行时依赖；下载的 `candidate-tools` 直接位于工具目录根）先核对入包 SHA-256，再解包隔离运行原包，验证 CLI 版本、核心库、冷启动/可见窗口/可观测界面响应/重启，最后产出 `release-candidate-manifest`。正式 `release.yml`、`release_orchestrator.py`、`release_publish.py` 共用同一 `release_candidate.py gate` 判据：同仓库同 SHA 的可信 `ci.yml` 运行、同一候选运行的全部必要 job 成功、manifest 的 `workflow_ref` 精确匹配可信分支引用、同一版本/架构原包 SHA-256 与验证记录齐全，Linux 发布环节不再编译；缺包/错 SHA/错版本/过期/篡改/错来源/必要检查失败或缺失一律阻断。正式 macOS/Windows 本机打包必须显式传 `--expected-commit` / `-ExpectedCommit`（核对完整 SHA 与无已跟踪改动）且禁止正式桌面路径 `--skip-build`，开发便携包（`build_app.sh`）、Trial 与 `--only-ext --skip-build` 不受影响；签名/安装/校验与提前打包入口保留。Firefox、Android、网站、扩展独立发布及审批入口不变。

## 1. 发版红线

- **禁止发布调试特性**：`crates/app/Cargo.toml` 的 `[features].default` 必须保持 `[]`；`gpui-driver`（`gpui-kit/driver` 测试驱动）与 `devtools` 只允许开发/测试构建，发布命令禁止 `--all-features` / `--features`，并必须显式带 `--locked`。由 `scripts/release_features.py` 在本地、CI 与发布流水线强制拦截。
- **禁止缺文案发版**：发版说明缺失、空白、过短或不含当前 tag 时 `scripts/release_verify.py` 直接拒绝发布。
- **扩展改动必须升号**：若相对上一个发布 tag（按版本排序的最近 tag，排除当前目标 tag/HEAD）`extension/` 有改动，而插件版本（`extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 三处）未同步递增，`release_verify.py` 直接报错拦截，防止发版静默跳过扩展打包；git 历史不可用或找不到上一个发布 tag 时会输出醒目警告而不是静默通过。发版前确保本地有完整 tag 历史（`git fetch --tags`）。
- **先草稿后公开**：GitHub Release 必须先以 `--draft` 创建并上传全部资产，核对远端资产清单、字节数、`gh release view --json assets` 返回的资产 `digest`（Linux 原包必须 `sha256` 与本地候选原包一致，已有 digest 的其它资产也必须一致）与 `SHA256SUMS.txt` 后再 `gh release edit --draft=false` 公开；任一端构建/校验失败不得发布半成品，缺平台、缺资产或哈希不匹配时合并/发布脚本必须非零退出。已公开的同名 Release 不得被覆盖，修订走下一个补丁版本。
- **隐私与数据隔离**：版本标签、安装包与仓库文件不得包含真实用户数据、个人路径、密钥或私人链接；本地验证必须隔离 `APPDATA` / `LOCALAPPDATA` / `HOME`，只使用临时目录与 `shared-mock/` 合成样本。
- **关键线上地址必须编入最终二进制**：反馈端点 `https://feedback-api.fullfold.xyz`、更新中转 `https://api.fullfold.xyz/v1/latest.json`、更新回退 GitHub API、遥测 `https://api.fullfold.xyz/v1/telemetry`、官网/项目/Releases 地址以源码常量为唯一真相源，由 `release_verify.py` 从最终二进制中检索确认。桌面端二进制校验全部适用地址；`fullfold-cli` 只校验由它链接的 `crates/core/` 地址子集（`ENDPOINT_SOURCES` 来源路径自动推导；桌面端专用的遥测地址不要求 CLI 编入）。
- **反馈地址按构建上下文校验**：正式 `dist`/`release` 且未设置 `FULLFOLD_FEEDBACK_ENDPOINT` 时要求编入默认反馈地址；设置了非空 `FULLFOLD_FEEDBACK_ENDPOINT`（须为合法 http/https URL）则要求编入该覆盖值、不要求默认地址；`--profile dev` 且无覆盖时不要求反馈地址，其余适用地址仍校验。打包脚本与发布脚本必须把同一构建档与覆盖值传给 `release_verify.py`。

## 2. 前置检查（本地）

```sh
python3 scripts/check.py --full                     # 桌面与扩展全量自检（含发布编排隔离演练、严格矩阵、成品自检）
python3 scripts/check.py --full --gui --allow-focus-steal   # 隔离桌面/VM 上运行必需真机矩阵（Windows 必需）
python3 scripts/check.py --full --matrix-ci-safe    # 夜间 CI：矩阵按 CI-safe 跑，真机项显式 skip/partial
python3 scripts/release_ci_gate.py --tag vx.y.z     # 发版前校验待打标签提交的完整 CI（只查询不触发任务）
python3 scripts/release_candidate.py --self-test    # 候选原包门禁/干净冷启动/正反例与发布预演离线自测
python3 scripts/release_candidate.py gate --tag vx.y.z --commit vx.y.z --verify-linux-file dist/vx.y.z/Fullfold-vx.y.z-linux-x86_64.tar.gz
python3 scripts/release_merge.py --self-test        # 三端产物合并/校验规则离线自测
python3 scripts/release_publish.py --self-test      # 本机直发编排规则离线自测
python3 -m unittest tools.harness.tests.test_release_orchestrator  # 发布编排隔离模拟自测（假 gh/ssh/scp/npx/pwsh，不联网；已接入 --full）
python3 scripts/release_online_verify.py --tag vx.y.z --check-repo-sync  # 发版前阻断官网/README 版本漂移
python3 scripts/layers.py                           # 分层依赖门禁
python3 scripts/release_features.py                 # 发版特性白名单 + --locked 检查
python3 scripts/release_verify.py --self-test       # 成品校验规则自测
python3 scripts/shared_mock.py --check              # 合成样本库仍合法、≤300 KB
```

桌面发版沿用仓库中已验过的 `website/demo/` 静态产物。单独更新网页演示时，先运行 `python3 scripts/check.py --web-demo`，再用 `scripts/build_web_demo.sh` 生成演示并在浏览器验收。

版本与文案同步：

1. `python3 scripts/version_assets.py --set x.y.z` 同步 `Cargo.toml` / `Cargo.lock` / 安装器 / 发布配置 / README 双份 / `whats_new.rs` / 官网直链 / `release.yml` dispatch 默认 tag。
2. 按 `docs/RELEASE-NOTES.md` 补齐应用内更新文案与双语 README「最近更新」区（4～6 条极简亮点 + 一行 Releases 链接，禁止占位），并准备一份双语 Release 正文 Markdown（含 `vx.y.z`）。
3. 仅当本次包含扩展发布时，把 `extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 提升到已发布基线的下一个补丁号；仅桌面发布时保持扩展基线不动。若相对上一个发布 tag 的 `extension/` 有改动但三处版本号未递增，`release_verify.py` 的扩展升号红线会拦住发版。
4. 先用 `python3 scripts/release_ci_gate.py --tag vx.y.z` 确认该提交可信 CI 成功：目标提交的 `ci.yml` 必须以同一次运行的最新 attempt 同时包含 Full gates、三端 Rust（ubuntu/windows/macos）与手动 `ci.yml` 严格 Windows 矩阵（`run_windows_strict_matrix=true`）且全部成功（普通非严格/未传 `candidate_tag` 的成功运行不能替代严格记录）；错版、失败、仍在跑、跳过、较新失败及 quick-only 成功都会被拒绝。候选入口直接复用已有手动 `ci.yml`（本批未合入/无正式新标签时也可从分支触发）：`gh workflow run ci.yml --ref <包含候选提交的分支> -f run_windows_strict_matrix=true -f candidate_tag=vx.y.z`；只有显式传 `candidate_tag` 才会运行同一次运行的 `Linux candidate build (x86_64)` 与 `Linux candidate clean cold start` 并产出候选原包与 manifest；普通手动 CI/PR/tag 的候选 job 保持 skipped。再在 `chore(release): vx.y.z` 提交打 `vx.y.z` 标签并推送；`scripts/hygiene.py --tag vx.y.z` 必须通过。推送标签会触发 `release.yml` 的 CI 证据/候选原包校验与扩展按需构建，Linux 只取用已验候选原包不重编。该校验只读取 GitHub Actions 记录，不创建标签或触发任务；直接 `git tag` 绕过脚本时无法拦截，标签后原门禁保持不变。

**候选 attempt 规则（fail-closed）**：候选门禁只接受**最新 attempt** 且 artifact manifest 的 `run.attempt` 与运行记录 `run_attempt` 完全一致、同一运行同时包含全部必需 job 与候选 build/verify job 成功的结果。GitHub 对同一 run 的 `gh run rerun --failed` 若只重跑非候选 job，新 attempt 不会产生对应候选原包，旧 attempt 的产物会因 attempt 不一致被拒绝（避免旧包混入）；需重跑整次候选或确保候选 build/verify 随最新 attempt 重跑。普通手动 CI（未传 `candidate_tag`）里候选 job 为 skipped，不算候选尝试，不会误拦仍有效的可信候选；真正运行过候选 job 的更晚失败/跳过严格检查的运行会阻断旧成功。

## 3. 三端构建与产物交换

产物统一落在 `dist/<tag>/`；每端目录都包含该端资产与该端 `SHA256SUMS.txt` 片段：

- **macOS 正式 dmg（Mac 本机，按架构）**：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-app --profile dist --expected-commit <候选完整 SHA>
  ./scripts/package_release.sh vx.y.z --only-app --profile dist --target x86_64-apple-darwin --expected-commit <候选完整 SHA>
  ```
  正式 `--only-app` 必须显式传完整 40 位 `--expected-commit`，脚本核对 HEAD 等于该提交、无已跟踪改动、目标 tag 等于 `Cargo.toml` 版本；禁止 `--only-app --skip-build`（无法证明旧二进制来自候选提交），开发便携用途仍走 `scripts/build_app.sh`，Trial 与 `--only-ext --skip-build` 保留。脚本内置 SDK ≥ 26 与 `minos == 13.0` 门禁（`macos_release_gate.py`）、扩展版本校验、`SHA256SUMS.txt` 生成，并在成品阶段调用 `artifact_verify.py`、`release_features.py` 与 `release_verify.py`（按角色校验桌面端/CLI 二进制端点、构建档与反馈覆盖上下文、资产清单与扩展升号红线）。两个架构依次跑完后 `dist/vx.y.z/` 应有 2 个 dmg 与一份覆盖它们的 `SHA256SUMS.txt`。
- **Windows 安装器 + 便携 zip（Windows 本机，需 Inno Setup 6 与 MSVC 工具链）**：
  ```powershell
  pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile dist -ExpectedCommit <候选完整 SHA>
  pwsh -File scripts/test_windows_installer.ps1 -Installer dist/vx.y.z/Fullfold-vx.y.z-windows-x64-setup.exe -SkipGuiLaunch
  ```
  正式发布必须显式传 `-ExpectedCommit <40 位候选完整 SHA>` 并核对 HEAD/无已跟踪改动；正式路径禁止 `-SkipBuild`（无法证明现有二进制来自候选提交），必须重新构建。Trial 入口保留，仍禁止与 `-SkipBuild` 组合。脚本写出 `Fullfold-vx.y.z-windows-x64-setup.exe`、`Fullfold-vx.y.z-windows-x64.zip` 与该端 `SHA256SUMS.txt` 片段。
- **Linux tar.gz（GitHub Ubuntu 云端，仅候选阶段构建一次）**：在候选提交上手动触发 `ci.yml`（`run_windows_strict_matrix=true` + 显式 `candidate_tag=vx.y.z`，分支即可触发，无需先合入或打标签）。同一次运行的 `Linux candidate build (x86_64)` 调 `scripts/package_linux_release.sh`（`--profile dist --locked`，保留路径重映射、`release_verify.py --partial` 与 `scan_build_paths.py` 校验）产出 `release-candidate-linux`；`Linux candidate clean cold start` 在独立全新 Ubuntu 22.04 容器（`shell: bash`；无源码 checkout、无 Rust/Node 构建工具；安装 fontconfig/DejaVu/Liberation 字体、xauth、Xvfb、xdotool 与 X11 的 `x11-apps`/`xwd`、`x11-utils` 运行时依赖；上传工具解压后位于 `candidate-tools/` 根，直接执行 `candidate-tools/release_candidate.py`）核对入包 SHA-256 后解包原包，用隔离 HOME/XDG/配置/图库验证 CLI 版本（真实 `counts.total/active` 契约）、核心库导入读取、Xvfb 下窗口冷启动、可见窗口尺寸、至少一个可观测界面响应（发送 `ctrl+comma` / `ctrl+2` 前后用 XWD 截帧比对变化）与重启，再产出 `release-candidate-manifest`。正式 `release.yml` 的 `linux` job 不再编译，只用 `release_candidate.py gate`（与 `release_publish.py`/编排器共用同一个短校验：直接复用 `release_ci_gate` 选定同 SHA 可信 `ci.yml` run/attempt，要求同次运行全部必要 job、候选 build/verify job、manifest 来源/版本/原包 SHA/验证记录齐全）校验并取同一候选原包上传 `release-linux`：
  ```sh
  gh workflow run ci.yml --ref <candidate-branch> -f run_windows_strict_matrix=true -f candidate_tag=vx.y.z
  gh run list --workflow ci.yml --limit 5
  gh workflow run release.yml -f tag=vx.y.z     # 已推标签会自动触发；本命令用于手动补跑/重跑
  gh run download <release-run-id> -n release-linux -D exchange/vx.y.z/linux
  ```
  缺候选原包、候选提交/目标版本不匹配、manifest 过期或 artifact 过期、字节篡改、错来源（仓库/工作流路径/`head_repository` 外仓 fork/PR/运行分支引用与 `workflow_ref` 不精确匹配/非 `workflow_dispatch`）、候选 job/完整 CI/干净验证缺失或失败、较新候选失败或严格检查被跳过都会阻断 `release.yml`、编排器与 `release_publish.py`；严禁本机重编 Linux 包绕过（合并与发布都会核对候选 manifest 原包 SHA-256）。
- **扩展正式 zip（仅扩展发版）**：`release.yml` 的 `extension` job 在 Ubuntu 上执行 `npm run build:release` 并用 `package_release.sh vx.y.z --only-ext --skip-build` 打包，上传 artifact `release-extension`（zip + 该端 `SHA256SUMS.txt`）；本机也可显式打包：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-ext
  ./scripts/package_release.sh vx.y.z --only-ext --skip-build   # 复用已构建的正式 dist
  gh run download <run-id> -n release-extension -D exchange/vx.y.z/extension
  ```

**交换目录约定**（可拷贝目录或先 zip 传输，解压后保持文件名不变）：

```text
exchange/vx.y.z/macos/      # Mac 本机 dist/vx.y.z/：2 个 dmg + SHA256SUMS.txt
exchange/vx.y.z/windows/    # Windows 本机 dist/vx.y.z/：setup.exe + zip + SHA256SUMS.txt
exchange/vx.y.z/linux/      # gh run download release-linux：tar.gz + SHA256SUMS.txt
exchange/vx.y.z/extension/  # 仅扩展发版：release-extension 解压出 zip + SHA256SUMS.txt
```

目录内只允许对应平台的预期资产与 `SHA256SUMS.txt` 片段；多文件、旧 tag 资产或片段缺失都会在合并阶段被拦截。

## 4. 合并与成品自检

```sh
# 三端片段汇合：校验每端片段哈希 → 重算总 SHA256SUMS.txt → 调 release_verify 规则复核
python3 scripts/release_merge.py --tag vx.y.z \
  --source windows=exchange/vx.y.z/windows \
  --source macos=exchange/vx.y.z/macos \
  --source linux=exchange/vx.y.z/linux \
  --expect-linux-sha256 <候选 manifest 中记录的 Linux 原包 SHA-256> \
  --out dist/vx.y.z --notes-file <发版说明.md>
# 本次包含扩展发布时追加：
#   --source extension=exchange/vx.y.z/extension --require-extension
```

`release_merge.py` 会拒绝缺平台/缺资产/多余或 tag 不一致文件/片段缺失/哈希不匹配/发版说明无效/候选原包 SHA 不一致，失败时非零退出且不覆盖已有输出目录；成功时在 `dist/vx.y.z/` 生成合并后的全部资产与总 `SHA256SUMS.txt`。`--expect-linux-sha256` 用于锁定合并进来的 Linux 包必须是候选 manifest 记录的同一原包（编排器与发布门禁都会强制）。

**无正式标签/草稿的发布预演**：用与正式发布相同的消费者入口 `release_publish.py --dry-run`；在没有本地正式 tag 或远端草稿时，只读预演可显式追加 `--commit <完整 40 位候选 SHA>`（仅 `--dry-run` 允许，正式发布传 `--commit` 会被拒绝）。预演同样使用云端候选原包组成的三端 `dist/`，以该完整提交跑 `release_ci_gate.py` 与 `release_candidate.py gate --verify-linux-file`、`release_verify.py` 全套只读门禁并打印计划，不调用 `gh`、不创建标签/草稿、不重跑 Linux 编译：
```sh
python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \
  --notes-file <发版说明.md> --dry-run --commit <候选完整 40 位 SHA>
```

其它成品校验命令（复用现有入口）：

```sh
# 本机已打好的成品目录（Windows 本机只要求本机平台资产，不误报缺少 macOS/Linux）
python3 scripts/release_verify.py --tag vx.y.z --dist dist/vx.y.z \
  --profile dist --notes-file <发版说明.md>

# 打包阶段只核对已产出资产的命名/数量/校验和（不要求补齐其它平台资产）
python3 scripts/release_verify.py --tag vx.y.z --dist dist/vx.y.z --partial \
  --profile dist

# 按二进制角色校验：桌面端全部适用地址 + fullfold-cli 的 crates/core/ 地址子集
python3 scripts/release_verify.py --tag vx.y.z --profile dist \
  --binary path/to/fullfold --cli-binary path/to/fullfold-cli

# 构建时用了 FULLFOLD_FEEDBACK_ENDPOINT 覆盖（或由同名环境变量自动读取）
python3 scripts/release_verify.py --tag vx.y.z --profile dist \
  --feedback-endpoint https://feedback.example.com/feedback \
  --binary path/to/fullfold

# 本地 dev 档构建：不要求反馈地址，其余适用地址仍校验
python3 scripts/release_verify.py --tag vx.y.z --profile dev \
  --binary target/debug/fullfold

# 仅执行扩展升号红线检查（相对上一个发布 tag）
python3 scripts/release_verify.py --tag vx.y.z --check-extension-bump

# 流水线全量：三端齐全 + 需要扩展时加 --require-extension
python3 scripts/release_verify.py --tag vx.y.z --dist dist/vx.y.z \
  --notes-file <发版说明.md> --profile dist --platforms all --require-extension
```

校验内容：资产名与 tag 一致（Windows `setup.exe` + `zip`、macOS `arm64`/`x86_64` dmg、Linux `tar.gz`、可选 `fullfold-extension-chromium-<tag>.zip`）、无多余文件、`SHA256SUMS.txt` 存在且逐项匹配、目录无未知子目录、发版说明有效、二进制含适用线上地址、扩展相对上一个发布 tag 有改动时版本号已递增。`--profile` 缺省为 `dist`；`--feedback-endpoint` 缺省读取环境变量 `FULLFOLD_FEEDBACK_ENDPOINT`。打包阶段可用 `--partial` 只核对已产出资产。

## 5. 本机直发流程（合并后发布）

`.github/workflows/release.yml` 只保留发版预检、候选原包消费与扩展按需构建：`meta` → `hygiene`（卫生、分层、发版特性白名单、样本库、成品规则与合并/发布脚本自测、**官网/README 同步预检**）与 `ci-evidence`（只读校验同仓库同 SHA 的 `ci.yml` 完整严格成功记录；不再调用 `ci.yml` 或重复执行 CI-safe `matrix` / `matrix-windows`）→ `extension`（仅扩展升号时）与 `linux`（用 `release_candidate.py gate` 校验并取用同一次候选运行的原包，不编译；仍重跑 `release_verify.py --partial` 与 `scan_build_paths.py` 后上传带 `SHA256SUMS.txt` 的 `release-linux` artifact）。`verify_published=true` 手动触发只跑发布后线上验真。

### 一次授权、可续跑编排（可选入口）

```sh
# 默认只演练：只读本地状态并打印计划，不写远端、不落状态
python3 scripts/release_orchestrator.py --tag vx.y.z --notes-file <发版说明.md> \
  --mac-ssh user@mac-host --mac-dir /path/to/fullfold \
  --windows-ssh user@win-host --windows-dir C:/path/to/fullfold \
  --execute            # 跑到草稿核对；失败/超时写状态与通知，可原命令续跑
python3 scripts/release_orchestrator.py ... --execute --publish   # 明确授权才公开并做发布后收尾
```

- `--execute` 前先核对候选提交 SHA 与 `Cargo.toml` 版本/tag，只维护既有 `release_ci_gate.py --json` 一套 CI 门禁状态机（`ok / missing / running / failed / api_error / usage_error`、`may_trigger`）：仅 `missing` 且 `may_trigger=true` 才在明确执行模式触发一次 `ci.yml`（`run_windows_strict_matrix=true -f candidate_tag=<tag>`，同一次运行并行完成完整 CI 与 Linux dist 单次构建）并等待；`running` 有界续等，`failed` / `api_error` / `usage_error` 直接停下不触发，等待超时重入不重复触发。候选原包只调用同一个短校验 `release_candidate.py gate --json`（与 `release.yml`/`release_publish.py` 同入口，直接复用 `release_ci_gate` 对同 SHA/可信来源/同次全部必要 job/较新失败的判定，并核对同一可信 run/attempt 的候选 build/verify job、manifest 来源/版本/原包 SHA/干净验证记录；不另维护候选搜索/触发/等待状态机，缺包/过期/篡改/来源或验证不符直接阻断；创建标签前与公开前复查候选 run/原包 SHA 未变化）。普通手动 CI 的候选 skipped job 不误拦；较新实际候选运行缺严格检查/非严格成功、外仓 fork、错 path、错 ref、PR 与最新 attempt 不匹配均阻断（attempt 规则见 §2）。成功后若需快进主线：先做普通快进（禁止 force），再用 `--main-quick-timeout` 限时核对**本次**同仓同 SHA `main` push 的 `ci.yml` 快检运行（绑定新 run id、排除快进前历史运行，要求 `Quick checks (dev)` 成功；远端主线已是目标则无需推送/等待本次快检）；随后复查严格证据、主线和标签状态，全部通过才创建/推送顺序新标签。快检失败、查不到、超时或主线/标签并发变化均不创建/推送标签；已有同 SHA 标签安全续接（草稿/发布后主线正常前进且仍包含候选提交时保持主线前进、不倒退重推），已有同名不同 SHA 标签、已存在更高版本或回退版本直接拒绝；快进后断点恢复不重复推送 main/tag。
- macOS / Windows 分别通过 `--mac-ssh/--mac-dir`、`--windows-ssh/--windows-dir`（SSH 配置可用 `--mac-ssh-config/--windows-ssh-config`）驱动既有 `package_release.sh` / `package_windows.ps1` + 安装器自测，并向打包脚本传入与候选一致的 `--expected-commit <sha>` / `-ExpectedCommit <sha>`（脚本同时核对目标 tag 与 Cargo.toml 版本、工作区无已跟踪改动）；与标签触发的 `release.yml` 等待/取件并行，精确绑定 run id 与 head SHA，校验交换目录资产命名/校验和、Linux 下载原包 SHA 与候选 manifest 一致，拒绝旧包、错 SHA 运行与旧 tag 文件；`release_merge.py` 合并时追加 `--expect-linux-sha256` 锁定候选原包。即使双端都用 SSH 远端打包，任何真实写入、发布和部署前仍会核对本机检出 HEAD 与候选 SHA 一致且工作区干净，拒绝未审工作区与恢复漂移；每个平台云端 artifact 必须来自同一次完整打包运行，禁止跨运行拼包。`--work-dir` / `--exchange-dir` / `--dist-dir` 允许仓内自定义目录，但写入状态前会拒绝仓库根/父目录、源码与 `website`、`.git`、符号链接逃逸及含跟踪文件的路径；工作区检查仅放行明确指定的未跟踪 `--notes-file` 与这些目录内编排器自有布局文件，仍严格拒绝 HEAD 不一致、全部已跟踪改动和目录内无关脏文件。
- 云端 `release.yml` 运行绑定失败或取消后，恢复时只续接更新的同仓、同 SHA、同标签且 jobs 含成功 Linux 构建（`--require-extension` 时含扩展构建）的正确打包运行，并排除错来源、错版本与旧产物；仅完成且确有验真执行、又无任何实际打包 job 的运行才判定为仅验真排除。未完成运行先有限等待、完成后才判断，失败/取消（即使 Linux skipped 或 jobs 为空）与不完整成功运行都会阻断，不会退回旧成功；已绑定旧成功、已下载部分产物或准备公开的恢复路径同样复查更新运行，发现更新失败即中止，禁止跨运行拼包或继续公开；运行列表/产物接口异常不会误触发新 `release.yml`，也不会绕过更新运行自身的失败。
- 合并后默认只跑 `release_publish.py --draft-only` 并核对草稿；只有显式 `--publish` 才调用 `release_publish.py --defer-online-verify` 公开（已公开状态续跑绝不重复公开），随后从候选精确提交 `git archive` 导出仅含跟踪文件的隔离 `website/` 目录并用 `npx wrangler pages deploy <隔离目录>/website --project-name <项目> --branch <分支>` 部署（不夹带未跟踪/忽略文件）。部署命令成功与线上确认分开记录：命令成功后按 `--website-confirm-timeout` 有限复查线上官网入口，超时仍为旧版时不标确认/完成，重跑可重新部署修复；已确认且线上仍为当前版本时跳过重复部署，更新中转/接口缓存问题不会无端重部署或重复公开；更新中转 `latest.json` 需刷新时从环境变量 `FULLFOLD_STATS_TOKEN` 读取 Worker Token（绝不写入状态/日志），最后执行 `release_online_verify.py --online --check-repo-sync`，通过前不会标记发布完成。
- 默认状态/通知/交换目录在 `<root>/dist/.release-orchestrator/`（可用 `--work-dir` / `--exchange-dir` / `--dist-dir` 覆盖）；每步原子落盘。失败退出码 1、等待超时退出码 3，通知写入 `<work-dir>/notices/<tag>.txt` 并提示原命令续跑；已完成步骤/已公开 Release 不重复触发或重复写入；主线快进后的本次 main push 快检绑定与验证结果写入状态，超时续等不会重复快进。无后台常驻轮询，仅在本次进程内按 `--poll-interval`/`--main-quick-timeout`/其它超时选项有界等待。

本机直发手动执行顺序（与上述编排等价，可按需分开执行）：

1. **准备与打 tag**：完成版本/文案/官网/README 同步（`release_online_verify.py --tag vx.y.z --check-repo-sync` 必须通过，否则 `release.yml` 预检阻断），并用 `.github/workflows/ci.yml` 手动候选用例（`-f run_windows_strict_matrix=true -f candidate_tag=vx.y.z`）确保目标提交同次运行具备完整严格 CI 与候选原包/干净验证 manifest（`release_ci_gate.py` 与 `release_candidate.py gate` 通过）；提交后打 `vx.y.z` 标签并推送，等待 `release.yml` 的 `ci-evidence`/hygiene 预检与 `release-linux` / `release-extension` artifact 完成。
2. **双机本机编打**：Mac 执行 §3 两条 `package_release.sh --only-app --expected-commit <完整候选 SHA>`；Windows 执行 `package_windows.ps1 -ExpectedCommit <完整候选 SHA>` 与安装器自测；把三端目录放入 §3 交换目录，下载 Linux/扩展 artifact。
3. **合并校验**：执行 §4 `release_merge.py`，确认 `dist/vx.y.z/` 含三端全部资产与重算后的总 `SHA256SUMS.txt`。
4. **本机直发**：
   ```sh
   python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \
     --notes-file <发版说明.md> [--require-extension]
   # 预演门禁与计划（不调用 gh）：追加 --dry-run
   # 只上传草稿并核对远端、暂不公开：追加 --draft-only
   ```
   `release_publish.py` 依次执行：
   - 发版前门禁：`hygiene.py --tag`、`layers.py`、`payload_limits.py`、`extension_version.py`、`version_assets.py --check`、`licences.py --check`、`release_features.py`、`shared_mock.py --check`、`artifact_verify.py` / `release_verify.py` / `release_online_verify.py` 自测、`release_online_verify.py --tag vx.y.z --check-repo-sync`（阻断官网/README 漂移）、`release_ci_gate.py --tag vx.y.z --commit vx.y.z`（校验标签提交完整 CI：Full gates + 三端 Rust + 严格 Windows 矩阵）、`release_candidate.py gate --tag vx.y.z --commit vx.y.z --verify-linux-file ...`（与 `release.yml`/编排器同一短校验：复用 `release_ci_gate` 选定的同一可信 run/attempt 与全部必要 job，核对候选 build/verify、manifest 来源/版本/原包 SHA/验证记录/未过期，待发布 Linux 原包 SHA-256 逐字节一致，阻断重编/换包绕道）与 `release_verify.py --tag vx.y.z --dist dist/vx.y.z --profile dist --platforms all --notes-file ... [--require-extension]`（含扩展升号、文案、资产与 SHA256SUMS 校验）。任一失败立即中止，不调用 `gh`。只读预演可在无本地 tag/远端草稿时用 `--dry-run --commit <完整 40 位 SHA>` 走同一消费者入口。
   - 先草稿后公开：查询同名 Release；若已公开则拒绝覆盖；否则 `gh release create ... --draft`（已有草稿则 `gh release upload --clobber` + `gh release edit --draft --notes-file`）。
   - 远端核对：比对草稿远端资产清单与本地逐项一致（名称 + 字节数），核对 `gh release view --json assets` 返回的 `digest`（Linux 原包必须与本地/候选原包 SHA-256 一致；已有 digest 的其它资产也必须一致），下载远端 `SHA256SUMS.txt` 并与本地逐字节比对；任一不符非零退出、不公开。复用远端原包，不重跑 Linux 编译。
   - 公开与线上验真：`gh release edit <tag> --draft=false` 后自动执行 `python3 scripts/release_online_verify.py --tag vx.y.z --online --website website/index.html --check-repo-sync [--require-extension]`（联网校验各平台下载链接 200/字节数、`SHA256SUMS.txt` 覆盖与非空、**实际请求 `https://fullfold.xyz/` 核对线上官网入口版本**、**实际请求 `https://api.fullfold.xyz/v1/latest.json` 核对 `tag_name` 与 `X-Fullfold-Cache` 非 `STALE`**，以及中英 README 同步）；失败打印回滚提示并非零退出。若因官网尚未部署或更新中转仍 `STALE` 导致失败，先完成下一步收尾并复验，不得跳过。上层编排先做官网部署与更新中转同步时，可对 `release_publish.py` 追加 `--defer-online-verify` 把线上验真延后到收尾之后统一执行。
5. **发布后收尾（强制，缺一不可）**：
   - **部署官网并校验线上域名**：在干净且 HEAD 等于发布提交的检出上，仅从该提交导出跟踪的 `website/`（例如 `git archive <tag> website | tar -x -C <隔离目录>`）后部署到 Cloudflare Pages 项目 `fullfold`（`npx wrangler pages deploy <隔离目录>/website --project-name fullfold --branch main`；避免夹带未跟踪/忽略文件；部署前确认线上项目确为 `fullfold.xyz`、`origin/main:website/` 已同步目标版本且零插件商店链接），再核对 `https://fullfold.xyz/` 首页不再出现旧版本号、下载入口全部指向 `vx.y.z` 且关键子页返回 200；只改仓库 `website/` 不算上线。
   - **刷新更新中转 `latest.json` 到新版本**：`curl -sS -D - https://api.fullfold.xyz/v1/latest.json` 必须返回 HTTP 200、`tag_name` 为新版本且 `X-Fullfold-Cache` 非 `STALE`。若仍为 `STALE`，用 Worker 的手动写入接口 `PUT /v1/latest.json`（Bearer `STATS_READ_TOKEN`，只存 Worker Secret，绝不写进仓库/日志/回报）灌入新版本 Release JSON，或核对并修复 D1 `latest_release_cache`（id=1）后清边缘缓存；同时排查上游 GitHub 拉取失败原因（常见为 Worker 未配置 `GITHUB_TOKEN` Secret，匿名 API 被限流；后续给 Worker 配只读 GitHub Token 可从根上消除 `STALE`）。
   - 复验：`python3 scripts/release_online_verify.py --tag vx.y.z --online --check-repo-sync [--require-extension]` 实测通过后才算发版完成。
6. **独立复核（可选）**：
   ```sh
   gh workflow run release.yml -f tag=vx.y.z -f verify_published=true   # 或本地直接跑：
   python3 scripts/release_online_verify.py --tag vx.y.z --online --website website/index.html [--require-extension] --check-repo-sync
   ```

手动复核：

```sh
gh release view vx.y.z --json isDraft,assets --jq '{draft: .isDraft, assets: [.assets[].name]}'
gh release download vx.y.z --pattern SHA256SUMS.txt --dir /tmp/fullfold-sums
python3 scripts/release_online_verify.py --tag vx.y.z --online --website website/index.html [--require-extension] --check-repo-sync
```

## 6. 合入前检查、候选包与需定点复验范围

### 6.1 演练与验证命令（可独立复跑）

```sh
python3 scripts/release_candidate.py --self-test   # 候选原包正反例 + 发布预演（原包最终 SHA 一致、release.yml 无编译）
python3 scripts/release_ci_gate.py --self-test     # CI 证据与 ci.yml/release.yml 接线契约（含稳定 PR job、候选 job、release 不得编译）
python3 scripts/release_publish.py --self-test     # 发布前门禁（含候选原包校验）与草稿/公开顺序
python3 scripts/release_merge.py --self-test       # 三端合并 + --expect-linux-sha256 正反例
python3 -m unittest tools.harness.tests.test_release_orchestrator
```

`release_candidate.py --self-test` 覆盖：正常候选通过；同一候选原包经 `release_merge` 后最终 SHA 与 manifest 一致且 Linux 发布环节无编译步骤；错 SHA、错版本、缺包、artifact 过期/被更新运行取代、字节篡改、错来源（仓库/引用/继承构建环境）、必要检查失败/缺失（完整 CI job、候选 job、干净冷启动/重启检查）分别被挡；以及本机替代夹具的 `verify-package` 正反例（真实 Linux 干净容器冷启动必须在候选运行中实跑，见 6.3）。

### 6.2 主线最小设置/验收（拟稿，本次不实际应用）

- 只在 `main` 分支保护中**新增**一个 Required status check：`Linux compile check`（`ci.yml` 中固定 job 名，来源必须是 GitHub Actions，App ID `15368`；push/PR 无路径过滤、无软跳过、无 `continue-on-error`，真实执行 `cargo check --profile quick --locked --workspace --all-targets`）；`Quick checks (dev)`、Full gates/三端 Rust/严格 Windows 矩阵、code review、force-push/删除保护等其余现有规则全部保持不变（本次不实际应用任何 GitHub 设置）。
- 验收方式：用一个隔离分支/PR **优先临时移除/改名 Linux `cfg` 分支实际需要的接口**（让真实 Linux 编译链报错），确认该 PR 的 `Linux compile check` 真实失败且可被主线保护拦住，不要只放 `compile_error!` 作为唯一负例；正常分支/PR 应通过同 job。不修改保护规则本身，不实际推送验证分支。
- 真实 GitHub 候选/发布演练需由项目负责人单独批准并触发（本批未应用任何 GitHub 设置、未推分支、未建 PR、未打正式标签）；历史运行 `#53255091179` / `#53261932807` / `#53260064805` 仅作为邻近基线（其中 Windows 装机记录在另一个 head SHA，不作本次证据）。

### 6.3 Linux 原包干净环境冷启动（必验）

- 候选运行中的 `Linux candidate clean cold start` job 是原包验收入口：独立全新 `ubuntu:22.04` 容器，只安装运行时库、字体（fontconfig/DejaVu/Liberation）、X11/Xvfb/xauth/xdotool 与 `x11-apps`（`xwd`）/`x11-utils` 及 `python3`，不 checkout 源码、不安装 Rust/Node/构建工具；含 `pipefail` 的步骤显式 `shell: bash`；工具 artifact 解压后位于 `candidate-tools/` 根（`release_candidate.py`、`release_ci_gate.py`、`release_verify.py` 直接可读）。下载 `release-candidate-linux` 后先核对 `SHA256SUMS.txt` 与原包 SHA-256，再解包校验文件/可执行位，用隔离 HOME/XDG/配置/图库运行 `fullfold-cli --version`、导入合成 Markdown 并以真实 `counts.total/active` 契约 `status` 读回，再在 Xvfb 下启动正式桌面包确认输出 `READY`、存在可见窗口且宽高有效，并通过至少一个可观测界面操作验证响应（向窗口发送 `ctrl+comma` / `ctrl+2`，用 `xwd` 截取操作前后 Xvfb 画面并确认字节变化；不能只发 Escape 看进程存活），退出后同一隔离图库二次冷启动并再次核对核心库可读；结果写入 `release-candidate-manifest`，缺失任何检查项即被发布门禁阻断。
- 本机无已部署的 Linux 容器/VM，本地仅用 `verify-package` 夹具验证脚本隔离流程与失败判定；真实 Linux 原包冷启动仍需批准后在 GitHub 候选运行（或另行授权隔离 Linux 资源）实跑并留证。

### 6.4 跨平台共用层改动与定点复验范围

- `scripts/package_release.sh`（macOS 本机提前包入口）：正式 `--only-app` 必须显式 `--expected-commit`（核对完整 SHA 与无已跟踪改动、tag 等于 Cargo.toml 版本）且拒绝 `--skip-build`；`--only-ext --skip-build`、开发便携 `build_app.sh` 与 Trial 保留。Mac 需定点复验错版/错提交/省略参数/脏树/正式 `--skip-build` 被拒绝，以及既有 SDK/minos/签名/dmg 与双架构、扩展 `--only-ext --skip-build` 流程保持可用。
- `scripts/package_windows.ps1`（Windows 本机提前包入口）：正式发布必须显式 `-ExpectedCommit` 且拒绝 `-SkipBuild`；Trial 入口保留；Windows 需定点复验错版/错提交/省略参数/正式 `-SkipBuild` 被拒绝、Inno Setup 安装器与便携 zip 产出及 `test_windows_installer.ps1` 不变。
- `scripts/release_orchestrator.py` / `release_publish.py` / `release_merge.py`（共享发布层）：编排器只保留 `release_ci_gate` 一套 CI 触发/等待状态机与 `release_candidate` 同一短校验（不再维护候选搜索/触发/等待状态机）；SSH 命令传 `--expected-commit` / `-ExpectedCommit`；草稿公开前核对远端资产 `digest` 与 Linux 候选原包 SHA-256；只读预演可用同一消费者入口 `release_publish.py --dry-run --commit <完整 40 位 SHA>`；合并 `--expect-linux-sha256` 锁定原包。Mac/Windows 需在各自本机平台复验 SSH 传参（含含空格路径引号）、本机打包与发布预检阻断路径；远端 Linux 资产 digest 核对与本地预演已通过离线自测/模拟，真实云端仍需批准后实跑。
- `scripts/release_ci_gate.py` / `ci.yml` / `release.yml`：PR 新增 `Linux compile check` 与候选 job（仅显式 `candidate_tag` 触发构建），`release.yml` Linux 环节移除编译改为消费候选；不改变 Mac/Windows 打包、扩展独立发布、网站演示独立流程及审批入口。
- 本机临时状态/测试库/安装隔离沿用既有要求：验证脚本仅使用临时目录/合成样本；不安装到日用软件、不碰真实图库、不写 Quiet。

## 7. 回滚与应急

- **公开前发现问题**：用 `--draft-only` 保持草稿不公开；删除错误资产或本地重跑 `release_merge.py` / `release_publish.py`，远端资产清单或 `SHA256SUMS.txt` 核对不通过时脚本不会公开。
- **公开后发现问题**：不要把同一版本资产静默替换成不同内容（`release_publish.py` 也拒绝覆盖已公开同名 Release）。优先发布下一个补丁版本（`version_assets.py --set` → 标签 → 双机/云端产物 → 合并 → 直发）修复；确需撤下时先 `gh release edit <tag> --draft=true` 暂停分发，再决定删除 Release 或标记说明（删除标签需同步评估自动更新与用户已下载安装包）。
- **线上验真失败**：`release_publish.py` 会非零退出并提示 `gh release edit <tag> --draft=true`；先暂停分发，核对官网/README、资产清单与 `SHA256SUMS.txt` 后修复，再用 `verify_published=true` 或本地 `release_online_verify.py --online` 复验。
- **扩展独立回滚**：扩展与桌面独立编号；只回退扩展时按 `scripts/extension_version.py` 校验已发布基线，不跟随桌面版本号跳号。
- **发布后补记**：核对 `release/extension-version.json` 的 `published_version`（若扩展发布）、官网直链与 README/Releases 链接；更新记录以 git 历史与 Release 页面为准。
