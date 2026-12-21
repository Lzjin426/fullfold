# Fullfold 发版防翻车手册

> 面向执行发版的人与自动化流水线。版本资产登记见 `release/version-assets.json`，更新文案模板见 `docs/RELEASE-NOTES.md`，仓库外资产见 `docs/RELEASE-ASSETS.md`，磁盘格式见 `docs/FORMAT.md`。

## 1. 发版红线

- **禁止发布调试特性**：`crates/app/Cargo.toml` 的 `[features].default` 必须保持 `[]`；`gpui-driver`（`gpui-kit/driver` 测试驱动）与 `devtools` 只允许开发/测试构建，发布命令禁止 `--all-features` / `--features`，并必须显式带 `--locked`。由 `scripts/release_features.py` 在本地、CI 与发布流水线强制拦截。
- **禁止缺文案发版**：发版说明缺失、空白、过短或不含当前 tag 时 `scripts/release_verify.py` 直接拒绝发布。
- **先草稿后公开**：GitHub Release 必须先以 `--draft` 创建并上传全部资产，核对远端资产清单与 `SHA256SUMS.txt` 后再 `gh release edit --draft=false` 公开；任一端构建/校验失败不得发布半成品。
- **隐私与数据隔离**：版本标签、安装包与仓库文件不得包含真实用户数据、个人路径、密钥或私人链接；本地验证必须隔离 `APPDATA` / `LOCALAPPDATA` / `HOME`，只使用临时目录与 `shared-mock/` 合成样本。
- **关键线上地址必须编入最终二进制**：反馈端点 `https://feedback-api.fullfold.xyz`、更新中转 `https://api.fullfold.xyz/v1/latest.json`、更新回退 GitHub API、遥测 `https://api.fullfold.xyz/v1/telemetry`、官网/项目/Releases 地址以源码常量为唯一真相源，由 `release_verify.py` 从最终二进制中检索确认。

## 2. 前置检查（本地）

```sh
python3 scripts/check.py --full                     # 全量自检（含扩展、wasm 门禁、成品自检）
python3 scripts/layers.py                           # 分层依赖门禁
python3 scripts/release_features.py                 # 发版特性白名单 + --locked 检查
python3 scripts/release_verify.py --self-test       # 成品校验规则自测
python3 scripts/shared_mock.py --check              # 合成样本库仍合法、≤300 KB
```

版本与文案同步：

1. `python3 scripts/version_assets.py --set x.y.z` 同步 `Cargo.toml` / `Cargo.lock` / 安装器 / 发布配置 / README 双份 / `whats_new.rs`。
2. 按 `docs/RELEASE-NOTES.md` 补齐应用内更新文案与双语 README「最近更新」区（4～6 条极简亮点 + 一行 Releases 链接，禁止占位）。
3. 仅当本次包含扩展发布时，把 `extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 提升到已发布基线的下一个补丁号；仅桌面发布时保持扩展基线不动。
4. 在 `chore(release): vx.y.z` 提交打 `vx.y.z` 标签并推送；`scripts/hygiene.py --tag vx.y.z` 必须通过。

## 3. 构建与打包

产物统一落在 `dist/<tag>/`：

- **macOS 正式 dmg（按架构）**：
  ```sh
  ./scripts/package_release.sh vx.y.z --only-app --profile dist
  ./scripts/package_release.sh vx.y.z --only-app --profile dist --target x86_64-apple-darwin
  ```
  脚本内置 SDK ≥ 26 与 `minos == 13.0` 门禁（`macos_release_gate.py`）、扩展版本校验、SHA256SUMS 生成，并在成品阶段调用 `release_features.py` 与 `release_verify.py`（二进制端点 + 资产清单）。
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
  --notes-file <发版说明.md>

# 打包阶段只核对已产出资产的命名/数量/校验和（不要求补齐其它平台资产）
python3 scripts/release_verify.py --tag vx.y.z --dist dist/vx.y.z --partial

# 仅校验最终二进制是否打入关键线上地址
python3 scripts/release_verify.py --tag vx.y.z --binary path/to/fullfold.exe

# 流水线全量：三端齐全 + 需要扩展时加 --require-extension
python3 scripts/release_verify.py --tag vx.y.z --dist release-assets \
  --notes-file release-notes.md --platforms all --require-extension
```

校验内容：资产名与 tag 一致（Windows `setup.exe` + `zip`、macOS `arm64`/`x86_64` dmg、Linux `tar.gz`、可选 `fullfold-extension-chromium-<tag>.zip`）、无多余文件、`SHA256SUMS.txt` 存在且逐项匹配、目录无未知子目录、发版说明有效、二进制含全部线上地址。打包阶段可用 `--partial` 只核对已产出资产。

## 5. GitHub Release 流程

`.github/workflows/release.yml` 负责：`hygiene`（卫生、分层、发版特性白名单、样本库、成品规则自测）→ `ci.yml` 三端全量 → 各平台编译打包 → `publish`：

1. 下载全部 artifacts 到 `release-assets/`，生成 `SHA256SUMS.txt` 与中英双语 release notes。
2. 运行 `scripts/release_verify.py --platforms all [--require-extension] --notes-file ...`；失败则中止，不创建 Release。
3. 以 `--draft` 创建/更新 GitHub Release 并上传资产。
4. 核对远端资产清单与本地 `release-assets/` 完全一致且包含 `SHA256SUMS.txt`。
5. 全部通过后 `gh release edit <tag> --draft=false` 公开。

手动复核：

```sh
gh release view vx.y.z --json isDraft,assets --jq '{draft: .isDraft, assets: [.assets[].name]}'
gh release download vx.y.z --pattern SHA256SUMS.txt --dir /tmp/fullfold-sums
```

## 6. 回滚与应急

- **公开前发现问题**：保持草稿不公开，删除错误资产或本地重跑打包/校验；必要时修复后重新触发 workflow。
- **公开后发现问题**：不要把同一版本资产静默替换成不同内容。优先发布下一个补丁版本（`version_assets.py --set` → 标签 → 流水线）修复；确需撤下时先 `gh release edit <tag> --draft=true` 暂停分发，再决定删除 Release 或标记说明（删除标签需同步评估自动更新与用户已下载安装包）。
- **扩展独立回滚**：扩展与桌面独立编号；只回退扩展时按 `scripts/extension_version.py` 校验已发布基线，不跟随桌面版本号跳号。
- **发布后补记**：核对 `release/extension-version.json` 的 `published_version`（若扩展发布）、官网直链与 README/Releases 链接；更新记录以 git 历史与 Release 页面为准。
