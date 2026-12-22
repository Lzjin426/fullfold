# Fullfold 发版防翻车手册

> 面向执行发版的人与自动化流水线。版本资产登记见 `release/version-assets.json`，更新文案模板见 `docs/RELEASE-NOTES.md`，仓库外资产见 `docs/RELEASE-ASSETS.md`，磁盘格式见 `docs/FORMAT.md`。

## 1. 发版红线

- **禁止发布调试特性**：`crates/app/Cargo.toml` 的 `[features].default` 必须保持 `[]`；`gpui-driver`（`gpui-kit/driver` 测试驱动）与 `devtools` 只允许开发/测试构建，发布命令禁止 `--all-features` / `--features`，并必须显式带 `--locked`。由 `scripts/release_features.py` 在本地、CI 与发布流水线强制拦截。
- **禁止缺文案发版**：发版说明缺失、空白、过短或不含当前 tag 时 `scripts/release_verify.py` 直接拒绝发布。
- **扩展改动必须升号**：若相对上一个发布 tag（按版本排序的最近 tag，排除当前目标 tag/HEAD）`extension/` 有改动，而插件版本（`extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 三处）未同步递增，`release_verify.py` 直接报错拦截，防止发版静默跳过扩展打包；git 历史不可用或找不到上一个发布 tag 时会输出醒目警告而不是静默通过。正式发版流水线需拉取完整 tag 历史（`fetch-depth: 0`）。
- **先草稿后公开**：GitHub Release 必须先以 `--draft` 创建并上传全部资产，核对远端资产清单与 `SHA256SUMS.txt` 后再 `gh release edit --draft=false` 公开；任一端构建/校验失败不得发布半成品。
- **隐私与数据隔离**：版本标签、安装包与仓库文件不得包含真实用户数据、个人路径、密钥或私人链接；本地验证必须隔离 `APPDATA` / `LOCALAPPDATA` / `HOME`，只使用临时目录与 `shared-mock/` 合成样本。
- **关键线上地址必须编入最终二进制**：反馈端点 `https://feedback-api.fullfold.xyz`、更新中转 `https://api.fullfold.xyz/v1/latest.json`、更新回退 GitHub API、遥测 `https://api.fullfold.xyz/v1/telemetry`、官网/项目/Releases 地址以源码常量为唯一真相源，由 `release_verify.py` 从最终二进制中检索确认。桌面端二进制校验全部适用地址；`fullfold-cli` 只校验由它链接的 `crates/core/` 地址子集（`ENDPOINT_SOURCES` 来源路径自动推导；桌面端专用的遥测地址不要求 CLI 编入）。
- **反馈地址按构建上下文校验**：正式 `dist`/`release` 且未设置 `FULLFOLD_FEEDBACK_ENDPOINT` 时要求编入默认反馈地址；设置了非空 `FULLFOLD_FEEDBACK_ENDPOINT`（须为合法 http/https URL）则要求编入该覆盖值、不要求默认地址；`--profile dev` 且无覆盖时不要求反馈地址，其余适用地址仍校验。打包脚本与发布流水线必须把同一构建档与覆盖值传给 `release_verify.py`。

## 2. 前置检查（本地）

```sh
python3 scripts/check.py --full                     # 全量自检（含严格矩阵、扩展、wasm 门禁、成品自检）
python3 scripts/check.py --full --gui --allow-focus-steal   # 隔离桌面/VM 上运行必需真机矩阵（Windows 必需）
python3 scripts/release_online_verify.py --tag vx.y.z --check-repo-sync  # 发版前阻断官网/README 版本漂移
python3 scripts/layers.py                           # 分层依赖门禁
python3 scripts/release_features.py                 # 发版特性白名单 + --locked 检查
python3 scripts/release_verify.py --self-test       # 成品校验规则自测
python3 scripts/shared_mock.py --check              # 合成样本库仍合法、≤300 KB
```

版本与文案同步：

1. `python3 scripts/version_assets.py --set x.y.z` 同步 `Cargo.toml` / `Cargo.lock` / 安装器 / 发布配置 / README 双份 / `whats_new.rs`。
2. 按 `docs/RELEASE-NOTES.md` 补齐应用内更新文案与双语 README「最近更新」区（4～6 条极简亮点 + 一行 Releases 链接，禁止占位）。
3. 仅当本次包含扩展发布时，把 `extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 提升到已发布基线的下一个补丁号；仅桌面发布时保持扩展基线不动。若相对上一个发布 tag 的 `extension/` 有改动但三处版本号未递增，`release_verify.py` 的扩展升号红线会拦住发版。
4. 在 `chore(release): vx.y.z` 提交打 `vx.y.z` 标签并推送；`scripts/hygiene.py --tag vx.y.z` 必须通过。

## 3. 构建与打包

产物统一落在 `dist/<tag>/`：

- **macOS 正式 dmg（按架构）**：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-app --profile dist
  ./scripts/package_release.sh vx.y.z --only-app --profile dist --target x86_64-apple-darwin
  ```
  脚本内置 SDK ≥ 26 与 `minos == 13.0` 门禁（`macos_release_gate.py`）、扩展版本校验、SHA256SUMS 生成，并在成品阶段调用 `release_features.py` 与 `release_verify.py`（按角色校验桌面端/CLI 二进制端点、构建档与反馈覆盖上下文、资产清单与扩展升号红线）。
- **Windows 安装器 + 便携 zip（需 Inno Setup 6 与 MSVC 工具链）**：
  ```powershell
  pwsh -File scripts/package_windows.ps1 -Tag vx.y.z -Profile dist
  pwsh -File scripts/test_windows_installer.ps1 -Installer dist/vx.y.z/Fullfold-vx.y.z-windows-x64-setup.exe -SkipGuiLaunch
  ```
- **Linux tar.gz**：由 `.github/workflows/release.yml` 的 Linux job 使用 `cargo build --profile dist --locked -p fullfold-app -p fullfold-cli` 构建并打包。
- **扩展正式 zip（仅扩展发版）**：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-ext
  ./scripts/package_release.sh vx.y.z --only-ext --skip-build   # 复用已构建的正式 dist
  ```

## 4. 成品自检（发布前必跑）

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
python3 scripts/release_verify.py --tag vx.y.z --dist release-assets \
  --notes-file release-notes.md --profile dist --platforms all --require-extension
```

校验内容：资产名与 tag 一致（Windows `setup.exe` + `zip`、macOS `arm64`/`x86_64` dmg、Linux `tar.gz`、可选 `fullfold-extension-chromium-<tag>.zip`）、无多余文件、`SHA256SUMS.txt` 存在且逐项匹配、目录无未知子目录、发版说明有效、二进制含适用线上地址、扩展相对上一个发布 tag 有改动时版本号已递增。`--profile` 缺省为 `dist`；`--feedback-endpoint` 缺省读取环境变量 `FULLFOLD_FEEDBACK_ENDPOINT`。打包阶段可用 `--partial` 只核对已产出资产。

## 5. GitHub Release 流程

`.github/workflows/release.yml` 负责：`hygiene`（卫生、分层、发版特性白名单、样本库、成品规则自测、**官网/README 同步预检**）→ `matrix`（CI-safe 契约/夹具/无 GUI 真实项）与 `matrix-windows`（Windows 严格真机矩阵，构建 debug devtools 并运行 `--all --gui --allow-focus-steal --strict`）→ `ci.yml` 三端全量 → 各平台编译打包 → `publish`（拉取完整 tag 历史并透传 `FULLFOLD_FEEDBACK_ENDPOINT` 仓库变量）→ `verify-published`（发布后线上验真）：

1. `hygiene` 运行 `python3 scripts/release_online_verify.py --tag "$TAG" --check-repo-sync`：官网 `website/index.html` 下载直链或中英 README 最新版本与 tag 不一致时直接阻断发版；发版清单必须先更新官网/README（当前仓库官网仍为 v0.1.7 快照，正式发版前需按清单同步）。
2. `matrix-windows` 以 `--strict` 执行真机矩阵 1/2/3 + core + perf + 矩阵 4 真实样本导出/headless 布局/故障注入/老图库升级；Windows 可运行的必需真机项不得 skip（`--strict` 下必需缺测即失败），只有 iCloud 授权 / 未启用在线授权等平台可选跳过计入报告清单。
3. `publish` 下载全部 artifacts 到 `release-assets/`，生成 `SHA256SUMS.txt` 与中英双语 release notes，并运行 `scripts/release_verify.py --profile dist --platforms all [--require-extension] --notes-file ...`（含扩展升号红线与按覆盖值计算的反馈地址校验）；失败则中止，不创建 Release。
4. 以 `--draft` 创建/更新 GitHub Release 并上传资产，核对远端资产清单与本地 `release-assets/` 完全一致且包含 `SHA256SUMS.txt`，全部通过后 `gh release edit <tag> --draft=false` 公开。
5. `verify-published` 在公开后运行 `python3 scripts/release_online_verify.py --tag "$TAG" --online --website website/index.html --check-repo-sync`（扩展发版时追加 `--require-extension`）：联网验证各平台下载链接 HTTP 200/字节数、`SHA256SUMS.txt` 覆盖且校验和非空、官网入口版本与中英 README 同步；任一项失败标红阻断，需发布补丁或回滚处理。

手动复核：

```sh
gh release view vx.y.z --json isDraft,assets --jq '{draft: .isDraft, assets: [.assets[].name]}'
gh release download vx.y.z --pattern SHA256SUMS.txt --dir /tmp/fullfold-sums
python3 scripts/release_online_verify.py --tag vx.y.z --online --website website/index.html [--require-extension] --check-repo-sync
```

## 6. 回滚与应急

- **公开前发现问题**：保持草稿不公开，删除错误资产或本地重跑打包/校验；必要时修复后重新触发 workflow。
- **公开后发现问题**：不要把同一版本资产静默替换成不同内容。优先发布下一个补丁版本（`version_assets.py --set` → 标签 → 流水线）修复；确需撤下时先 `gh release edit <tag> --draft=true` 暂停分发，再决定删除 Release 或标记说明（删除标签需同步评估自动更新与用户已下载安装包）。
- **扩展独立回滚**：扩展与桌面独立编号；只回退扩展时按 `scripts/extension_version.py` 校验已发布基线，不跟随桌面版本号跳号。
- **发布后补记**：核对 `release/extension-version.json` 的 `published_version`（若扩展发布）、官网直链与 README/Releases 链接；更新记录以 git 历史与 Release 页面为准。
