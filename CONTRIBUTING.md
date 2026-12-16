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
# 日常增量编译与定向单测（推荐 --profile quick，本仓轻度优化 + 依赖全优化）
cargo check --profile quick --locked -p fullfold-app -p fullfold-core -p fullfold-cli
cargo test  --profile quick --locked -p fullfold-app --lib

# 完整 release 构建（应用 + 随包 CLI）
cargo build --release --locked -p fullfold-app -p fullfold-cli

# 浏览器扩展
cd extension && npm ci && npm test && npm run build
```

- 所有 Cargo 命令带 `--locked`；升级依赖单独提交 `Cargo.lock` 并同步 `THIRD_PARTY.md`。
- 本地 debug / `cargo run` 默认为 **Fullfold Dev** 身份（标题 `[DEV]`、独立 `fullfold-dev` 配置/日志、桥端口 `47810–47819`、关闭自动更新），绝不触碰正式版图库与设置。
- **日常验证按改动范围执行**（编译 + 相关测试 + 必要的真样本核验），不跑全量 `check.py`；`.github/workflows/ci.yml` 仅支持手动 `workflow_dispatch`，PR 不会自动触发云端 CI。
- Windows 若 `%TEMP%` 含空格，`scripts/check.py` 会自动为子进程切换无空格临时目录；手工验证须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向临时隔离目录。

## 3. 门禁脚本与提交钩子

```sh
python3 scripts/check.py                   # 11 步全量发版门禁（见下表）
python3 scripts/check.py --fast            # cargo check 代替全量测试
python3 scripts/check.py --skip-extension  # 跳过扩展测试与构建
```

| 脚本 | 职责 |
|---|---|
| `scripts/hygiene.py` | 隐私/密钥/禁入路径/GPUI 圆角/结构防膨胀棘轮（R1–R5，`hygiene_ratchet.json`）/`AGENTS.md`==`CLAUDE.md`/tag 校验；`--staged` 扫暂存区，`--self-test` 跑规则自测 |
| `scripts/payload_limits.py` | 真桥 / 核心库 / 扩展 / 测试假桥的 **5 组**载荷限额一致性校验 |
| `scripts/extension_version.py` | 扩展版本门禁：核对 `manifest.json` / `package.json` / `package-lock.json` 与 `release/extension-version.json` 已发布基线；开发产物必须带 `version_name` 开发后缀（含产物内容短指纹）、正式产物无开发标记，禁止跳号（`--self-test` 含正反例，`--check-dist/--check-zip` 供打包脚本校验产物） |
| `scripts/version_assets.py` | `release/version-assets.json` 全量核对（5 个工作区包、安装器、双份 README、官网直链、内置亮点）；`--set x.y.z` 一键同步 |
| `scripts/licences.py` | 由 `Cargo.lock` 与 `extension/package-lock.json` 生成或 `--check` 校验 `THIRD_PARTY.md` |
| `scripts/release_checklist.py` | 按 git diff 自动计算 T0/T1/T2 风险分层与双端必测检查单 |
| `scripts/check.py` | 11 步串联：hygiene / hygiene 自测 / 技能脚本自测 / 载荷限额 / 扩展版本 / 版本资产 / 版本资产自测 / 许可 / 发版清单自测 / Rust 测试 / 扩展测试+构建+真桥联调 |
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

## 5. 双端打包

- **macOS 开发版**：`./scripts/build_app.sh`（产出 `Fullfold Dev.app`，`--install` 装入 `/Applications` 且不覆盖正式版）。
- **扩展开发预览 zip（默认带开发后缀与内容指纹）**：`./scripts/package_extension_dev.sh`（产物 `dist/extension-dev/fullfold-extension-chromium-0.2.7-dev+[g<短 sha>[.dirty].]c<8位内容指纹>.zip` 与同名 `.sha256`，包内显示版本与包名一致；无 git 时仍带 `...-0.2.7-dev+c<8位内容指纹>.zip`；`--skip-build` 复用 `extension/dist`，源码版本必须等于已发布基线）。
- **macOS 正式 dmg 与扩展 zip（显式分离入口，二选一）**：
  ```sh
  ./scripts/package_release.sh v0.0.2 --only-app
  ./scripts/package_release.sh v0.0.2 --only-app --target x86_64-apple-darwin
  ./scripts/package_release.sh v0.0.2 --only-ext
  ```
  当前为 ad-hoc 签名未公证，首次打开按 README 的 `xattr -cr /Applications/Fullfold.app` 放行。`--only-app` 只打桌面端，不构建/校验/打包扩展、不要求扩展升号；仅桌面端发版时 `release.yml` 的扩展任务自动跳过，不按旧号打包未发布改动。`--only-ext` 只打正式扩展 zip，源码必须已 patch +1 到已发布基线下一号（当前 `0.2.8`，拒绝旧号与跳号），包内 `manifest.version` 为扩展自己的版本且无开发标记，zip 内清单与 `extension/dist` 一致；文件名沿用桌面 release tag（`fullfold-extension-chromium-v<桌面版本>.zip`）。
- **Windows 正式安装器 + 便携 zip（需 Inno Setup 6）**：
  ```powershell
  pwsh -File scripts/package_windows.ps1 -Tag v0.0.2 -Profile dist
  pwsh -File scripts/test_windows_installer.ps1 -Installer dist/v0.0.2/Fullfold-v0.0.2-windows-x64-setup.exe -SkipGuiLaunch
  ```
  安装器默认免管理员安装到 `%LOCALAPPDATA%\Programs\Fullfold`，卸载不删图库；未代码签名会有 SmartScreen 提示。

## 6. 发版流程与总闸

1. **同步版本资产**：用 `python3 scripts/version_assets.py --set x.y.z` 联动更新 `Cargo.toml`、`Cargo.lock`、`fullfold.iss`、`release.yml`、官网直链、双份 README 与 `whats_new.rs`；补齐更新说明并将旧版本条目压到 3 行以内。扩展与技能包独立编号，不随应用版本联动：扩展日常开发与普通开发打包保持 `release/extension-version.json` 的已发布基线（当前 `0.2.7`），只在构建产物写入 `version_name` 开发后缀；仅明确正式发版时才把 `extension/public/manifest.json`、`extension/package.json`、`extension/package-lock.json` 同步 patch +1（当前 `0.2.8`，禁止跳号），用 `scripts/package_release.sh <tag> --only-ext` 打正式扩展 zip（只接受下一号、自动拒绝带开发标记的产物；仅桌面端发版不必升扩展号，工作流会跳过扩展打包与上传）；正式发布后把 `release/extension-version.json` 的 `published_version` 更新为刚发布的版本。仓库外资产按 `docs/RELEASE-ASSETS.md` 核对。
2. **发版总闸（4 条红线）**：
   - 本地跑通全量 `python3 scripts/check.py` 与 `python3 scripts/hygiene.py --tag v<版本>`（不可跳过任何步骤）；
   - 手动触发 `.github/workflows/ci.yml`（`workflow_dispatch`）并确认三端矩阵全绿；
   - 按 `python3 scripts/release_checklist.py --version v<版本>` 在 GitHub 发版 Issue 完成双端必测项勾选（T0 免手工复测 / T1 快检 / T2 七类平台高危面逐项真机验证；验收记录不进 git）；
   - 经维护者确认后，在专门发版提交（`chore(release): v<版本>`）上打 tag `v<版本>` 并推送，由 `.github/workflows/release.yml` 自动构建三端产物、`SHA256SUMS.txt` 并发布 Release。
3. **发版后抽查**：核对 `SHA256SUMS.txt`、Windows 安装/卸载/PATH 清理、macOS dmg 挂载与 `xattr` 放行、双端随包 `fullfold-cli` 与应用内更新检查。

## 7. 公开仓库与提交约定

- 禁止提交密钥/证书（`.env*`、`*.key`/`*.pem`/`*.p12`）、个人本机路径、私人协作链接、真实用户数据、截图日志与过程草稿（`reports/`、`docs/CONTRACT-*`、`docs/PLAN-*`、`docs/reference/`、`docs/evidence-*`、`fullfold-evidence/`）。
- 依赖变更同步运行 `python3 scripts/licences.py` 更新 `THIRD_PARTY.md`；修改 `AGENTS.md` 必须逐字节同步 `CLAUDE.md`。
- 提交信息用简短祈使句（`feat:` / `fix:` / `docs:` / `refactor:` / `perf:` / `chore:`），一次提交只做一件事。
