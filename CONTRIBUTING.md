# 参与 Fullfold 开发

感谢参与。Fullfold 是本地优先的桌面应用：Rust + GPUI 的桌面端、独立核心库、MV3 浏览器扩展与本地桥。
本文件是**操作类流程的单一真相源**：从开箱构建到三端发版都在这里；代理必须遵守的硬规则与代码约定见 `AGENTS.md`。

## 1. 环境要求

| 依赖 | 版本 | 说明 |
|---|---|---|
| Rust | 1.100.1 | 由 `rust-toolchain.toml` 固定，`rustup` 会自动安装 |
| Node.js | 20.19+ 或 22.12+（CI 用 22） | 只构建/测试浏览器扩展时需要（Vite 8 引擎要求） |
| Python | 3.8+ | 门禁脚本只用标准库；`smoke_gui.py`（Windows 截图）需 Pillow，`build_showcase.py`/`frame_showcase.py` 需 Pillow |

- **Windows**：Visual Studio 的 C++ 生成工具（MSVC 链接器）；打安装器另需 **Inno Setup 6**（`ISCC.exe`），VC++ 运行库从 VS 目录随包携带。
- **macOS**：Xcode Command Line Tools（`xcode-select --install`）；真窗口冒烟与宣发截图脚本会在本机编译 Swift 辅助程序。

Linux 额外需要 GPUI 的构建依赖（与 `.github/workflows/release.yml` 一致）：

```sh
sudo apt-get install -y pkg-config libxkbcommon-dev libxkbcommon-x11-dev \
  libfontconfig1-dev libfreetype6-dev libwayland-dev libx11-xcb-dev \
  libvulkan-dev libssl-dev
```

## 2. 源码构建、本地运行与双端打包

```sh
# 桌面应用（debug）
cargo build --locked -p fullfold-app

# 桌面应用 + 随包命令行工具（release）
cargo build --release --locked -p fullfold-app -p fullfold-cli

# 跑测试
cargo test --workspace --locked

# 浏览器扩展
cd extension
npm ci            # 首次或 node_modules 缺失时
npm test          # vitest（jsdom）
npm run build     # tsc --noEmit + 两次 vite 打包
```

- 所有 Cargo 命令都带 `--locked`；需要升级依赖时单独提交 `Cargo.lock`。
- 本地 debug 构建（`cargo run` / `cargo build`）默认是**开发版**身份：应用名 `Fullfold Dev`、
  窗口标题带 `[DEV]`、本地桥用 47810–47819 端口段、不参与应用内自动更新；开发版使用独立的
  `fullfold-dev` 配置、日志与本地数据目录，首次启动读不到正式版的 `last`/`recent`，不会打开
  正式版真实图库。正式版目录与老用户升级路径完全不变。
- **macOS 开发版打包**：`scripts/build_app.sh` 产出 `Fullfold Dev.app`（Bundle ID
  `com.lzjin.fullfold.dev`，绝不覆盖 `/Applications/Fullfold.app`）；`--install` 会装到
  `/Applications/Fullfold Dev.app` 并删除仓库内构建副本。正式包必须走 `package_release.sh`。
- **Windows 开发版**：直接 `cargo run --locked -p fullfold-app`，即 `target\debug\fullfold.exe`，
  身份为 `Fullfold Dev`；开发版不提供安装器，正式包必须走 `package_windows.ps1`（脚本会强制
  `FULLFOLD_DEV_EDITION=0`）。
- 平台相关代码必须用 `cfg(target_os = ...)` 收口：Windows 走 WebView2，macOS 走 WKWebView，Linux 编译成安全空桩。
- Windows 上如果 `%TEMP%` 含空格，`scripts/check.py` 会自动给子进程换一个无空格临时目录；手动跑 cargo 时也可以自己把 `TEMP`/`TMP` 指到无空格目录。

### 2.1 macOS 正式打包（dmg）

```sh
./scripts/package_release.sh v0.0.2                 # dmg + 扩展 zip
./scripts/package_release.sh v0.0.2 --only-app --target x86_64-apple-darwin
```

产物在 `dist/v0.0.2/`，dmg 内含 `fullfold-cli`。当前为 **ad-hoc 签名、未做 Apple 公证**；
被 Gatekeeper 拦截时按 README 的 `xattr -cr /Applications/Fullfold.app` 放行。

### 2.2 Windows 正式打包与安装器自检

```powershell
# 需要 Inno Setup 6（ISCC.exe）与 VS C++ 工具；同时产出 setup.exe 与便携 zip
pwsh -File scripts/package_windows.ps1 -Tag v0.0.2 -Profile dist

# 安装器端到端自检：静默安装到含空格/中文临时目录、写入用户 PATH、GUI 启动、彻底卸载
pwsh -File scripts/test_windows_installer.ps1 `
  -Installer dist/v0.0.2/Fullfold-v0.0.2-windows-x64-setup.exe -SkipGuiLaunch
```

- 安装器默认装到 `%LOCALAPPDATA%\Programs\Fullfold`（免管理员），卸载不删本地图库；
  安装向导的「将 fullfold-cli 加入用户 PATH」默认不勾选。
- 安装器未做代码签名，首次运行会出现 SmartScreen「未知发布者」提示（更多信息 → 仍要运行）。
- `test_windows_installer.ps1` 检测到正式安装记录会拒绝运行，仅在一次性隔离环境才加 `-Force`。

## 3. 一键自检、真窗口冒烟与提交钩子

```sh
python scripts/check.py            # 10 步：卫生/卫生自测/技能脚本/限额/插件版本/版本资产/许可/发版规则/Rust/扩展(含真桥联调)
python scripts/check.py --fast     # cargo check 替代全量测试，扩展测试仍会跑
python scripts/check.py --install  # 缺 node_modules 时先 npm ci
python scripts/check.py --skip-extension  # 纯 Rust 改动，跳过扩展测试与构建
```

| 脚本 | 作用 |
|---|---|
| `scripts/hygiene.py` | 扫描全部 git 跟踪文件：本机路径/用户名、密钥与私钥、私人协作链接、禁入目录（含任意层级 `node_modules/`、`.env*`）、>1 MB 大文件、`AGENTS.md` 与 `CLAUDE.md` 是否存在且逐字节一致、版本号是否合法 semver 与 tag 匹配；`--staged` 扫描暂存区 |
| `scripts/payload_limits.py` | 真桥 / 核心库 / 扩展 / 测试假桥的 6 组载荷限额防漂移 |
| `scripts/version_assets.py` | 版本资产登记表：`Cargo.toml`/`Cargo.lock`、Windows 安装器、两份 README 滚动更新记录、内置版本亮点逐项一致；`--set x.y.z` 一条命令同步（含重新生成 lock）；仓库外资产见 `docs/RELEASE-ASSETS.md` |
| `scripts/licences.py` | 依据 `Cargo.lock` 与 `extension/package-lock.json` 生成或校验 `THIRD_PARTY.md` |
| `scripts/check.py` | 顺序执行上述门禁 + Rust 测试 + 扩展测试/构建 + 扩展 ↔ 真桌面桥联调 |
| `scripts/release_checklist.py` | 按两个引用之间的改动自动算跨平台必测项（T0/T1/T2）、是否需重编扩展，输出可粘进 GitHub 发版检查单的 Markdown |
| `scripts/build_app.sh` | macOS 开发版 `Fullfold Dev.app` 打包（`--install` 可装到 `/Applications`） |
| `scripts/package_release.sh` | macOS 正式 dmg + Chromium 扩展 zip |
| `scripts/package_windows.ps1` | Windows 安装器 (.exe) + 便携 zip，随包 VC++ 运行库 |
| `scripts/test_windows_installer.ps1` | Windows 安装器静默安装/卸载/PATH 清理端到端自检 |
| `scripts/smoke_gui.py` | 真窗口 GUI 冒烟与截图（macOS / Windows） |
| `scripts/build_showcase.py`、`scripts/frame_showcase.py` | 生成 README/宣发截图（Pillow；macOS 另需 Xcode CLT） |
| `scripts/hooks/pre-commit` | opt-in 钩子，提交前用 `hygiene.py --staged` 秒级扫描暂存区 |

启用钩子（推荐）：`git config core.hooksPath scripts/hooks`；关闭：`git config --unset core.hooksPath`。

### 3.1 日常验证与发版前门禁

日常改一个模块时，验证只针对改动范围，不必每次都跑全套：

```sh
cargo build -p fullfold-app                      # 编完整程序，界面与功能一样不少
cargo test -p fullfold-app reader_pane::          # 只跑相关模块的测试
cargo check -p fullfold-core                      # 只要类型通过，可以更省
```

日常提交与推送按改动范围验证即可，不要求跑完整门禁，也不盯 CI。完整的 `python scripts/check.py` 与三端（Windows / macOS / Linux）验证只在发版前做，且不得用 `--fast`、`--skip-extension` 或只跑相关测试代替：

```sh
python scripts/check.py
```

- 第一次全量构建慢是正常的；后续增量只重编改动过的 crate。
- 默认在同一条开发线内复用同一 worktree 与隔离 `CARGO_TARGET_DIR` 顺序做多个需求，避免每个需求一次冷编译；跨 worktree 的编译缓存复用用 sccache（见 §7）。

### 3.2 真窗口冒烟（`scripts/smoke_gui.py`）

- 需要**已解锁的交互桌面**且窗口能拿到前台；锁屏、远程会话或前台被抢占会判失败。
- Windows 还需 Pillow（`pip install pillow`）；macOS 需 Xcode CLT，窗口置前依赖辅助功能权限。
- 常用参数：`--out-dir <仓库外目录>`、`--scenes 01-gallery,05-quicklook`、`--skip-build`、
  `--keep-work`；证据默认写到系统临时目录 `fullfold-evidence/gui-smoke/`。
- 严禁在用户正在使用桌面时循环反复弹窗调试。

## 4. 公开仓库与本地私有文件

| 类别 | 归属 | 例子 |
|---|---|---|
| 源码、构建与自检脚本 | **公开仓库** | `crates/`、`extension/`、`scripts/`、`tools/` |
| 面向用户的文档 | **公开仓库** | `README*.md`、`docs/CORE-API.md`、`docs/PERFORMANCE-BENCH.md`、`docs/AGENT_INSTALL.md`、`docs/ATTRIBUTION.md`、`CONTRIBUTING.md` |
| 第三方许可 | **公开仓库（生成）** | `THIRD_PARTY.md`，由 `scripts/licences.py` 生成 |
| 内部评审/验收记录 | **只放本地** | `reports/`（已 gitignore） |
| 契约草稿与阶段性方案 | **只放本地** | `docs/CONTRACT-*`、`docs/PLAN-*`（已 gitignore） |
| 竞品参考素材 | **只放本地** | `docs/reference/`（已 gitignore） |
| 截图、基准证据、临时库 | **只放本地** | 系统临时目录下的 `fullfold-evidence/` |
| 密钥、证书、环境变量 | **绝不落盘到仓库** | `.env`、`*.pem`、`*.key`、`*.p12` |

`scripts/hygiene.py` 与 CI 会把上表右侧「只放本地 / 绝不落盘」的条目拦下来，误加也会在 PR 里失败。

## 5. 隐私、密钥与用户数据红线

- **不硬编码本机路径**：个人临时目录、私有工作目录、带用户名的绝对路径都不行。测试里用 `std::env::temp_dir()`、`/tmp` 或系统通用目录；示例用户一律用 `alice` / `bob` / `example`。
- **不提交任何密钥或凭据**：API Key、token、私钥、证书、配对码、浏览器导出文件都不行。怀疑泄露时先在对应平台吊销，再清理 git 历史。
- **不提交私人协作链接**：飞书、Notion 等内部文档链接属于工作资料，不属于公开仓库。
- **不读写用户真实数据**：测试、基准、手工验证必须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向隔离目录；禁止触碰用户真实图库与正式设置目录。PowerShell 示例：

  ```powershell
  $env:APPDATA = "$env:TEMP\fullfold-audit\appdata"
  $env:LOCALAPPDATA = "$env:TEMP\fullfold-audit\localappdata"
  $env:TEMP = "C:\fullfold-tmp"   # 路径不要带空格
  ```

- 发现仓库里已有的历史泄露，请在 PR 描述里说明，不要只做 `git rm` 了事。

## 6. 第三方许可

`THIRD_PARTY.md` 是从锁文件生成的清单，**不要手改**：

```sh
python scripts/licences.py          # 依赖变化后重新生成
python scripts/licences.py --check  # CI 校验是否最新
```

新增依赖时：确认许可证与项目（GPLv3）兼容 → 更新锁文件并提交 → 重新生成 `THIRD_PARTY.md`（同一提交）。

## 7. 共享编译与多 worktree

Rust 冷编译慢（release 全量约 8–10 分钟），每个新 worktree 的隔离 `target/` 还要再付一份依赖编译成本。默认策略是先复用工作树与编译产物，再考虑跨 worktree 共享缓存。

### 7.1 默认：一个工作树顺序做多个需求

- 同一批或同一主题的多个需求（低风险小修、同类前端改动、可串行的后续修正）在**同一 worktree、同一分支、同一隔离 `CARGO_TARGET_DIR`** 内顺序完成；增量编译通常 1–3 分钟，提交按需求分开（一次提交只做一件事），复核按分支的累计范围做一次。
- 线内构建纪律：不 `cargo clean`、不删隔离 target；构建失败先修再编，不靠重建 target 绕过。
- 只有这些情况才新开 worktree：①需要并行推进的车道；②需要独立回滚或独立复核的高风险改动；③与在飞工作树会频繁冲突的共享文件；④跨模块大改。新工作树从最新基线拉分支，target 按既有规则隔离。

### 7.2 跨 worktree 共享编译缓存（sccache）

多 worktree / 多分支并行编译时推荐 sccache，所有 worktree 共用同一份 Rust 编译缓存：

```sh
# Windows（安装后重开终端，让 PATH 生效）
winget install --id Mozilla.sccache -e
# 或 choco install sccache
# macOS
brew install sccache

sccache --version
```

在 `~/.cargo/config.toml` 写入：

```toml
[build]
rustc-wrapper = "sccache"
# PATH 未生效或安装路径含空格时用绝对路径（TOML 里用正斜杠）：
# rustc-wrapper = "C:/Users/alice smith/.cargo/bin/sccache.exe"
```

- Windows 已打开的终端不会自动刷新 PATH；`sccache --version` 找不到时就写绝对路径。
- 用户名或安装目录含空格：用引号包裹绝对路径并保留正斜杠；仍异常时把缓存指到无空格目录：
  `SCCACHE_DIR=C:/sccache-cache`（PowerShell：`$env:SCCACHE_DIR = "C:\sccache-cache"`）。
- 验证命中：`sccache --show-stats`；首次构建仍会完整编译，之后新 worktree 直接命中缓存。
- **不要为此共享 `CARGO_TARGET_DIR`**：多个 worktree 共用 target 会带来构建锁竞争、产物互相覆盖、
  分支切换后增量失效；sccache 只共享 rustc 编译缓存，不共享产物，因此零锁冲突。
- sccache 只缓存编译，不缓存最终链接；链接阶段仍按本机速度执行。

## 8. 双设备协同开发与三端发版流程

两台电脑分工：**设备 A** 写代码并自测，**云端三端 CI** 做编译与测试兜底，**设备 B** 在另一台机器补测平台差异，最后一起过发版总闸。
**验收记录只写在 GitHub 发版检查单 Issue 里，不提交进 git 仓库。**

### 8.1 四步闭环

1. **设备 A：开发自检与交棒**
   - `python scripts/check.py` 全绿；
   - README.md 与 README.zh-CN.md 的功能描述与「Recent updates / 更新记录」已同步本次版本；面向用户的 `docs/`（如 `CORE-API.md`）在接口或用法有变时一并更新；
   - 本机隔离库真机验（配置目录指向临时目录，不碰真实图库）；
   - 生成检查单：`python scripts/release_checklist.py --version v<版本>`，把输出粘进 Issue（模板见 `.github/ISSUE_TEMPLATE/release-checklist.md`），勾掉已测项、写清未覆盖项。
2. **云端三端 CI**：PR 上 `hygiene-and-extension` 与 `rust (ubuntu-22.04 / windows-2022 / macos-15)` 全绿。
3. **设备 B：拉代码补测与回勾**
   - 拉取分支，先跑 `python scripts/release_checklist.py --platform <windows|macos|linux>` 看本平台要测什么；
   - **只要改过 `extension/**` 或本地桥：先 `cd extension && npm ci && npm run build`，再到浏览器扩展管理页点刷新**；
   - 一律用隔离库与隔离配置目录（`APPDATA` / `LOCALAPPDATA` / `HOME` 指向临时目录）；
   - 测完回 Issue 勾选本平台条目并写明结果（公开 Issue 附截图或日志片段须脱敏）；发现平台坑修完回推后，只补测受影响项。
4. **发版总闸与双端抽查**：4 条红线全部满足才打 tag 发版，发版后按 8.5 双端抽查。

### 8.2 风险分层（T0 / T1 / T2）

这是发版必测等级，与开发线的轻线/中线/重线分级无关。

| 等级 | 覆盖的改动 | 必须做什么 |
|---|---|---|
| **T0** | 文档、CI、测试与门禁脚本本身 | 云端三端 CI 全绿即可，设备 B 免手工真机复测 |
| **T1** | 其余源码与资源（含新文件兜底） | 本平台 2 分钟快检，并把触发文件对应的功能过一遍 |
| **T2** | 七个平台原生高危面：内嵌网页快照、窗口外观与浮层、输入法与快捷键/剪贴板/拖拽、Quiet 导出与含空格中文路径、大图缓存与滚动性能、应用内更新与打包依赖、本地桥与扩展联调 | 双端真机逐条打勾，缺一条不过总闸 |

整体等级取改动文件里的最高值；判定与必测项一律以 `scripts/release_checklist.py` 的输出为准。

### 8.3 发版前 4 条硬红线

1. 云端三端 CI 全绿（`hygiene-and-extension` + 三个平台的 Rust 矩阵）；
2. GitHub 发版检查单里双端必测项全部勾选，并写明验证结论（公开 Issue 附截图或日志片段须脱敏）；
3. `python scripts/hygiene.py --tag v<版本>` 与 `python scripts/check.py` 全过；
4. 获得维护者明确同意后，才执行打 tag 与推送发布。

### 8.4 产物与版本

- `Cargo.toml` 的 `workspace.package.version` 必须与 tag 一致（`hygiene.py --tag` 强校验）；扩展与技能包按自身变更 bump，门禁只校验 semver。
- 版本号联动位置全部登记在 `release/version-assets.json`：改版本用 `python scripts/version_assets.py --set x.y.z` 一条命令同步 `Cargo.toml`/`Cargo.lock`/`fullfold.iss`/两份 README/内置版本亮点，`python scripts/check.py` 会拦截任何漏改；扩展与技能包独立编号不联动。仓库外资产（商店 listing、截图重拍、隐私页日期、Release notes、安装包人工验证、CI 告警）按 `docs/RELEASE-ASSETS.md` 核对。
- 产物：macOS `arm64` + `x86_64` 两个 dmg（内含 `fullfold-cli`）、Windows x64 安装器 (`.exe`) + 便携 zip、Linux x86_64 tar.gz、扩展 zip，以及 `SHA256SUMS.txt`。
- 发布由 `.github/workflows/release.yml` 驱动，卫生检查与三端构建全部成功才发布 Release；打 tag 由维护者执行。
- **tag 必须打在专门的发版提交上**（`chore(release): v<版本>`），不要在功能提交上直接打 tag——GitHub Actions 默认拿提交信息当运行标题与 Release 摘要，功能提交会让发版记录看起来像零散改动（workflow 已用 `run-name` 固定显示 `Release v<版本>`，但提交本身仍应是发版提交）。

### 8.5 发版后双端抽查（必做）

- `SHA256SUMS.txt` 与全部下载产物逐一比对一致；
- **Windows**：`setup.exe` 安装/卸载正常；卸载后用户 PATH 无残留、本地图库不受影响；首次启动出现 SmartScreen 提示时确认可继续；
- **macOS**：dmg 挂载、拖入 `/Applications` 正常；当前 ad-hoc 未公证，确认 Gatekeeper 提示与 `xattr` 放行步骤有效；
- 双端随包 `fullfold-cli` 可执行；应用内更新检查与失败降级正常。

## 9. 提交约定

- 提交信息用简短祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` / `chore:` 前缀；一次提交只做一件事。
- 提交前确认 `git status` 干净：没有日志、临时库、截图、基准结果、`node_modules`、`dist/`。
- 行为变更在 PR 里附上：跑过的命令、基准前后对比、必要的截图（仓库外路径即可）。
- 修改 `AGENTS.md` 时必须同步 `CLAUDE.md`（卫生门禁会逐字节比对）。
