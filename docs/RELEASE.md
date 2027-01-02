# Fullfold 发版防翻车手册

> 面向执行发版的人与自动化流水线。版本资产登记见 `release/version-assets.json`，更新文案模板见 `docs/RELEASE-NOTES.md`，仓库外资产见 `docs/RELEASE-ASSETS.md`，磁盘格式见 `docs/FORMAT.md`。

## 0. 长期发版规范（自 v0.1.9 起）

- **macOS 安装包在 Mac 本机编打**：用 `scripts/package_release.sh --only-app` 产出 arm64 / x86_64 dmg（含 SDK ≥ 26、`minos == 13.0`、`artifact_verify.py`、`release_verify.py` 门禁）。
- **Windows 安装包在 Windows 本机编打**：用 `scripts/package_windows.ps1` 产出 `setup.exe`、便携 `zip` 与该端 `SHA256SUMS.txt` 片段。
- **Linux 包由 GitHub Ubuntu 云端打包**：`.github/workflows/release.yml` 只编译上传 Linux（以及按需的扩展）artifact，不再云端编打 macOS / Windows，也不再直接创建 GitHub Release。
- **本机合并直发**：三端 `dist/<tag>/` 产物片段经 `scripts/release_merge.py` 校验合并后，用 `scripts/release_publish.py` 跑齐发版前门禁、先上传草稿并核对远端资产清单与 `SHA256SUMS.txt`，再公开并做发布后线上验真。
- **一次授权、可续跑编排**：`scripts/release_orchestrator.py` 串联同 SHA 完整严格 CI 校验/按需触发、主线快进与标签、双机 SSH 打包与云端 artifact 并行取件、合并、草稿核对、明确 `--publish` 才公开、官网部署/更新中转刷新与线上验真；默认只演练，状态可断点续跑（见 §5）。
- **发布后收尾强制项**：部署 `website/` 到 Cloudflare Pages 并核对线上 `https://fullfold.xyz/` 已切到新版本；刷新并核对 `https://api.fullfold.xyz/v1/latest.json` 的 `tag_name` 为新版本且 `X-Fullfold-Cache` 非 `STALE`；最后由 `release_online_verify.py --online` 实际请求线上官网与更新中转验证通过，缺一不算发版完成。
- 日常 push/PR 只跑轻量快检（`scripts/check.py --dev`）；夜间 `schedule` 与手动 `workflow_dispatch` 跑全量；发版预检的 CI 证据只读复用同仓库同 SHA 的 `ci.yml` 完整严格成功记录，不再调用 `ci.yml` 或重复跑矩阵（见 `CONTRIBUTING.md`）。

## 1. 发版红线

- **禁止发布调试特性**：`crates/app/Cargo.toml` 的 `[features].default` 必须保持 `[]`；`gpui-driver`（`gpui-kit/driver` 测试驱动）与 `devtools` 只允许开发/测试构建，发布命令禁止 `--all-features` / `--features`，并必须显式带 `--locked`。由 `scripts/release_features.py` 在本地、CI 与发布流水线强制拦截。
- **禁止缺文案发版**：发版说明缺失、空白、过短或不含当前 tag 时 `scripts/release_verify.py` 直接拒绝发布。
- **扩展改动必须升号**：若相对上一个发布 tag（按版本排序的最近 tag，排除当前目标 tag/HEAD）`extension/` 有改动，而插件版本（`extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 三处）未同步递增，`release_verify.py` 直接报错拦截，防止发版静默跳过扩展打包；git 历史不可用或找不到上一个发布 tag 时会输出醒目警告而不是静默通过。发版前确保本地有完整 tag 历史（`git fetch --tags`）。
- **先草稿后公开**：GitHub Release 必须先以 `--draft` 创建并上传全部资产，核对远端资产清单与 `SHA256SUMS.txt` 后再 `gh release edit --draft=false` 公开；任一端构建/校验失败不得发布半成品，缺平台、缺资产或哈希不匹配时合并/发布脚本必须非零退出。已公开的同名 Release 不得被覆盖，修订走下一个补丁版本。
- **隐私与数据隔离**：版本标签、安装包与仓库文件不得包含真实用户数据、个人路径、密钥或私人链接；本地验证必须隔离 `APPDATA` / `LOCALAPPDATA` / `HOME`，只使用临时目录与 `shared-mock/` 合成样本。
- **关键线上地址必须编入最终二进制**：反馈端点 `https://feedback-api.fullfold.xyz`、更新中转 `https://api.fullfold.xyz/v1/latest.json`、更新回退 GitHub API、遥测 `https://api.fullfold.xyz/v1/telemetry`、官网/项目/Releases 地址以源码常量为唯一真相源，由 `release_verify.py` 从最终二进制中检索确认。桌面端二进制校验全部适用地址；`fullfold-cli` 只校验由它链接的 `crates/core/` 地址子集（`ENDPOINT_SOURCES` 来源路径自动推导；桌面端专用的遥测地址不要求 CLI 编入）。
- **反馈地址按构建上下文校验**：正式 `dist`/`release` 且未设置 `FULLFOLD_FEEDBACK_ENDPOINT` 时要求编入默认反馈地址；设置了非空 `FULLFOLD_FEEDBACK_ENDPOINT`（须为合法 http/https URL）则要求编入该覆盖值、不要求默认地址；`--profile dev` 且无覆盖时不要求反馈地址，其余适用地址仍校验。打包脚本与发布脚本必须把同一构建档与覆盖值传给 `release_verify.py`。

## 2. 前置检查（本地）

```sh
python3 scripts/check.py --full                     # 桌面与扩展全量自检（含发布编排隔离演练、严格矩阵、成品自检）
python3 scripts/check.py --full --gui --allow-focus-steal   # 隔离桌面/VM 上运行必需真机矩阵（Windows 必需）
python3 scripts/check.py --full --matrix-ci-safe    # 夜间 CI：矩阵按 CI-safe 跑，真机项显式 skip/partial
python3 scripts/release_ci_gate.py --tag vx.y.z     # 发版前校验待打标签提交的完整 CI（只查询不触发任务）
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
4. 先用 `python3 scripts/release_ci_gate.py --tag vx.y.z` 确认该提交可信 CI 成功：目标提交的 `ci.yml` 必须以同一次运行的最新 attempt 同时包含 Full gates、三端 Rust（ubuntu/windows/macos）与手动 `ci.yml` 严格 Windows 矩阵（`run_windows_strict_matrix=true`）且全部成功（兼容局部重试，不支持跨运行/跨 attempt 拼接证据）；错版、失败、仍在跑、跳过、较新失败及 quick-only 成功都会被拒绝。再在 `chore(release): vx.y.z` 提交打 `vx.y.z` 标签并推送；`scripts/hygiene.py --tag vx.y.z` 必须通过。推送标签会触发 `release.yml` 的 CI 证据校验/发版预检与 Linux/扩展 artifact 构建。该校验只读取 GitHub Actions 记录，不创建标签或触发任务；直接 `git tag` 绕过脚本时无法拦截，标签后原门禁保持不变。

## 3. 三端构建与产物交换

产物统一落在 `dist/<tag>/`；每端目录都包含该端资产与该端 `SHA256SUMS.txt` 片段：

- **macOS 正式 dmg（Mac 本机，按架构）**：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-app --profile dist
  ./scripts/package_release.sh vx.y.z --only-app --profile dist --target x86_64-apple-darwin
  ```
  脚本内置 SDK ≥ 26 与 `minos == 13.0` 门禁（`macos_release_gate.py`）、扩展版本校验、`SHA256SUMS.txt` 生成，并在成品阶段调用 `artifact_verify.py`、`release_features.py` 与 `release_verify.py`（按角色校验桌面端/CLI 二进制端点、构建档与反馈覆盖上下文、资产清单与扩展升号红线）。两个架构依次跑完后 `dist/vx.y.z/` 应有 2 个 dmg 与一份覆盖它们的 `SHA256SUMS.txt`。
- **Windows 安装器 + 便携 zip（Windows 本机，需 Inno Setup 6 与 MSVC 工具链）**：
  ```powershell
  pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile dist
  pwsh -File scripts/test_windows_installer.ps1 -Installer dist/vx.y.z/Fullfold-vx.y.z-windows-x64-setup.exe -SkipGuiLaunch
  ```
  产出 `Fullfold-vx.y.z-windows-x64-setup.exe`、`Fullfold-vx.y.z-windows-x64.zip` 与该端 `SHA256SUMS.txt` 片段。
- **Linux tar.gz（GitHub Ubuntu 云端）**：`release.yml` 的 `linux` job 用 `cargo build --profile dist --locked -p fullfold-app -p fullfold-cli` 构建打包，生成 Linux `SHA256SUMS.txt` 片段并用 `release_verify.py --partial` 自检，上传 artifact `release-linux`。
  ```sh
  gh workflow run release.yml -f tag=vx.y.z     # 已推标签会自动触发；本命令用于手动补跑/重跑
  gh run list --workflow release.yml --limit 5
  gh run download <run-id> -n release-linux -D exchange/vx.y.z/linux
  ```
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
  --out dist/vx.y.z --notes-file <发版说明.md>
# 本次包含扩展发布时追加：
#   --source extension=exchange/vx.y.z/extension --require-extension
```

`release_merge.py` 会拒绝缺平台/缺资产/多余或 tag 不一致文件/片段缺失/哈希不匹配/发版说明无效，失败时非零退出且不覆盖已有输出目录；成功时在 `dist/vx.y.z/` 生成合并后的全部资产与总 `SHA256SUMS.txt`。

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

`.github/workflows/release.yml` 只保留发版预检与 Linux/扩展 artifact 构建：`meta` → `hygiene`（卫生、分层、发版特性白名单、样本库、成品规则与合并/发布脚本自测、**官网/README 同步预检**）与 `ci-evidence`（只读校验同仓库同 SHA 的 `ci.yml` 完整严格成功记录；不再调用 `ci.yml` 或重复执行 CI-safe `matrix` / `matrix-windows`）→ `extension`（仅扩展升号时）与 `linux`（构建并上传带 `SHA256SUMS.txt` 片段的 artifact）。`verify_published=true` 手动触发只跑发布后线上验真。

### 一次授权、可续跑编排（可选入口）

```sh
# 默认只演练：只读本地状态并打印计划，不写远端、不落状态
python3 scripts/release_orchestrator.py --tag vx.y.z --notes-file <发版说明.md> \
  --mac-ssh user@mac-host --mac-dir /path/to/fullfold \
  --windows-ssh user@win-host --windows-dir C:/path/to/fullfold \
  --execute            # 跑到草稿核对；失败/超时写状态与通知，可原命令续跑
python3 scripts/release_orchestrator.py ... --execute --publish   # 明确授权才公开并做发布后收尾
```

- `--execute` 前先核对候选提交 SHA 与 `Cargo.toml` 版本/tag，调用 `release_ci_gate.py --json` 校验同 SHA 完整严格 CI。门禁以机器可读 `status` 区分 `ok / missing / running / failed / api_error / usage_error` 并给出 `may_trigger`：仅 `missing` 且 `may_trigger=true` 才在明确执行模式触发一次 `ci.yml`（`run_windows_strict_matrix=true`）并等待；`running` 有界续等，`failed` / `api_error` / `usage_error` 直接停下不触发，等待超时重入不重复触发，同一候选 run 不重复触发。成功后若需快进主线：先做普通快进（禁止 force），再用 `--main-quick-timeout` 限时核对**本次**同仓同 SHA `main` push 的 `ci.yml` 快检运行（绑定新 run id、排除快进前历史运行，要求 `Quick checks (dev)` 成功；远端主线已是目标则无需推送/等待本次快检）；随后复查严格证据、主线和标签状态，全部通过才创建/推送顺序新标签。快检失败、查不到、超时或主线/标签并发变化均不创建/推送标签；已有同 SHA 标签安全续接（草稿/发布后主线正常前进且仍包含候选提交时保持主线前进、不倒退重推），已有同名不同 SHA 标签、已存在更高版本或回退版本直接拒绝；快进后断点恢复不重复推送 main/tag。
- macOS / Windows 分别通过 `--mac-ssh/--mac-dir`、`--windows-ssh/--windows-dir`（SSH 配置可用 `--mac-ssh-config/--windows-ssh-config`）驱动既有 `package_release.sh` / `package_windows.ps1` + 安装器自测；与标签触发的 `release.yml` 等待/取件并行，精确绑定 run id 与 head SHA，校验交换目录资产命名/校验和，拒绝旧包、错 SHA 运行与旧 tag 文件。即使双端都用 SSH 远端打包，任何真实写入、发布和部署前仍会核对本机检出 HEAD 与候选 SHA 一致且工作区干净，拒绝未审工作区与恢复漂移；每个平台云端 artifact 必须来自同一次完整打包运行，禁止跨运行拼包。`--work-dir` / `--exchange-dir` / `--dist-dir` 允许仓内自定义目录，但写入状态前会拒绝仓库根/父目录、源码与 `website`、`.git`、符号链接逃逸及含跟踪文件的路径；工作区检查仅放行明确指定的未跟踪 `--notes-file` 与这些目录内编排器自有布局文件，仍严格拒绝 HEAD 不一致、全部已跟踪改动和目录内无关脏文件。
- 云端 `release.yml` 运行绑定失败或取消后，恢复时只续接更新的同仓、同 SHA、同标签且 jobs 含成功 Linux 构建（`--require-extension` 时含扩展构建）的正确打包运行，并排除错来源、错版本与旧产物；仅完成且确有验真执行、又无任何实际打包 job 的运行才判定为仅验真排除。未完成运行先有限等待、完成后才判断，失败/取消（即使 Linux skipped 或 jobs 为空）与不完整成功运行都会阻断，不会退回旧成功；已绑定旧成功、已下载部分产物或准备公开的恢复路径同样复查更新运行，发现更新失败即中止，禁止跨运行拼包或继续公开；运行列表/产物接口异常不会误触发新 `release.yml`，也不会绕过更新运行自身的失败。
- 合并后默认只跑 `release_publish.py --draft-only` 并核对草稿；只有显式 `--publish` 才调用 `release_publish.py --defer-online-verify` 公开（已公开状态续跑绝不重复公开），随后从候选精确提交 `git archive` 导出仅含跟踪文件的隔离 `website/` 目录并用 `npx wrangler pages deploy <隔离目录>/website --project-name <项目> --branch <分支>` 部署（不夹带未跟踪/忽略文件）。部署命令成功与线上确认分开记录：命令成功后按 `--website-confirm-timeout` 有限复查线上官网入口，超时仍为旧版时不标确认/完成，重跑可重新部署修复；已确认且线上仍为当前版本时跳过重复部署，更新中转/接口缓存问题不会无端重部署或重复公开；更新中转 `latest.json` 需刷新时从环境变量 `FULLFOLD_STATS_TOKEN` 读取 Worker Token（绝不写入状态/日志），最后执行 `release_online_verify.py --online --check-repo-sync`，通过前不会标记发布完成。
- 默认状态/通知/交换目录在 `<root>/dist/.release-orchestrator/`（可用 `--work-dir` / `--exchange-dir` / `--dist-dir` 覆盖）；每步原子落盘。失败退出码 1、等待超时退出码 3，通知写入 `<work-dir>/notices/<tag>.txt` 并提示原命令续跑；已完成步骤/已公开 Release 不重复触发或重复写入；主线快进后的本次 main push 快检绑定与验证结果写入状态，超时续等不会重复快进。无后台常驻轮询，仅在本次进程内按 `--poll-interval`/`--main-quick-timeout`/其它超时选项有界等待。

本机直发手动执行顺序（与上述编排等价，可按需分开执行）：

1. **准备与打 tag**：完成版本/文案/官网/README 同步（`release_online_verify.py --tag vx.y.z --check-repo-sync` 必须通过，否则 `release.yml` 预检阻断），并确保目标提交已有同次完整严格 `ci.yml` 成功记录（`release_ci_gate.py` 通过）；提交后打 `vx.y.z` 标签并推送，等待 `release.yml` 的 `ci-evidence`/hygiene 预检与 `release-linux` / `release-extension` artifact 完成。
2. **双机本机编打**：Mac 执行 §3 两条 `package_release.sh --only-app`；Windows 执行 `package_windows.ps1` 与安装器自测；把三端目录放入 §3 交换目录，下载 Linux/扩展 artifact。
3. **合并校验**：执行 §4 `release_merge.py`，确认 `dist/vx.y.z/` 含三端全部资产与重算后的总 `SHA256SUMS.txt`。
4. **本机直发**：
   ```sh
   python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \
     --notes-file <发版说明.md> [--require-extension]
   # 预演门禁与计划（不调用 gh）：追加 --dry-run
   # 只上传草稿并核对远端、暂不公开：追加 --draft-only
   ```
   `release_publish.py` 依次执行：
   - 发版前门禁：`hygiene.py --tag`、`layers.py`、`payload_limits.py`、`extension_version.py`、`version_assets.py --check`、`licences.py --check`、`release_features.py`、`shared_mock.py --check`、`artifact_verify.py` / `release_verify.py` / `release_online_verify.py` 自测、`release_online_verify.py --tag vx.y.z --check-repo-sync`（阻断官网/README 漂移）、`release_ci_gate.py --tag vx.y.z --commit vx.y.z`（校验标签提交完整 CI：Full gates + 三端 Rust + 严格 Windows 矩阵）与 `release_verify.py --tag vx.y.z --dist dist/vx.y.z --profile dist --platforms all --notes-file ... [--require-extension]`（含扩展升号、文案、资产与 SHA256SUMS 校验）。任一失败立即中止，不调用 `gh`。
   - 先草稿后公开：查询同名 Release；若已公开则拒绝覆盖；否则 `gh release create ... --draft`（已有草稿则 `gh release upload --clobber` + `gh release edit --draft --notes-file`）。
   - 远端核对：比对草稿远端资产清单与本地逐项一致（名称 + 字节数），下载远端 `SHA256SUMS.txt` 并与本地逐字节比对；任一不符非零退出、不公开。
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

## 6. 回滚与应急

- **公开前发现问题**：用 `--draft-only` 保持草稿不公开；删除错误资产或本地重跑 `release_merge.py` / `release_publish.py`，远端资产清单或 `SHA256SUMS.txt` 核对不通过时脚本不会公开。
- **公开后发现问题**：不要把同一版本资产静默替换成不同内容（`release_publish.py` 也拒绝覆盖已公开同名 Release）。优先发布下一个补丁版本（`version_assets.py --set` → 标签 → 双机/云端产物 → 合并 → 直发）修复；确需撤下时先 `gh release edit <tag> --draft=true` 暂停分发，再决定删除 Release 或标记说明（删除标签需同步评估自动更新与用户已下载安装包）。
- **线上验真失败**：`release_publish.py` 会非零退出并提示 `gh release edit <tag> --draft=true`；先暂停分发，核对官网/README、资产清单与 `SHA256SUMS.txt` 后修复，再用 `verify_published=true` 或本地 `release_online_verify.py --online` 复验。
- **扩展独立回滚**：扩展与桌面独立编号；只回退扩展时按 `scripts/extension_version.py` 校验已发布基线，不跟随桌面版本号跳号。
- **发布后补记**：核对 `release/extension-version.json` 的 `published_version`（若扩展发布）、官网直链与 README/Releases 链接；更新记录以 git 历史与 Release 页面为准。
