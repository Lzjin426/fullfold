# 参与 Fullfold 开发

感谢参与。Fullfold 是本地优先的桌面应用：Rust + GPUI 的桌面端、独立核心库、MV3 浏览器扩展与本地桥。
本文件写给第一次提交代码的人，也写给长期维护者：**从开箱构建到三端发版**都在这里。

## 1. 环境要求

| 依赖 | 版本 | 说明 |
|---|---|---|
| Rust | 1.100.1 | 由 `rust-toolchain.toml` 固定，`rustup` 会自动安装 |
| Node.js | 20+（CI 用 22） | 只构建/测试浏览器扩展时需要 |
| Python | 3.8+ | 仓库脚本（`scripts/*.py`）只用标准库，无需 pip 安装 |

Linux 额外需要 GPUI 的构建依赖（与 `.github/workflows/release.yml` 一致）：

```sh
sudo apt-get install -y pkg-config libxkbcommon-dev libxkbcommon-x11-dev \
  libfontconfig1-dev libfreetype6-dev libwayland-dev libx11-xcb-dev \
  libvulkan-dev libssl-dev
```

Windows 需要 Visual Studio 的 C++ 生成工具（MSVC 链接器）；macOS 需要 Xcode Command Line Tools。

## 2. 源码构建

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
  窗口标题带 `[DEV]`、本地桥用 47810–47819 端口段、且不参与应用内自动更新；macOS 本地打包用
  `scripts/build_app.sh` 产出 `Fullfold Dev.app`（Bundle ID `com.lzjin.fullfold.dev`，绝不覆盖
  `/Applications/Fullfold.app`）；带 `--install` 装到 `/Applications` 后会删掉仓库内的构建副本，
  避免 Spotlight 搜出两个同名 `Fullfold Dev`。正式发版脚本会把身份固定为 `Fullfold`。开发版使用独立的
  `fullfold-dev` 配置与日志目录，首次启动读不到正式版的 `last`/`recent`，不会自动打开正式版
  真实图库；正式版目录与老用户升级路径完全不变。
- 平台相关代码必须用 `cfg(target_os = ...)` 收口：Windows 走 WebView2，macOS 走 WKWebView，Linux 编译成安全空桩。
- Windows 上如果 `%TEMP%` 含空格，`scripts/check.py` 会自动给子进程换一个无空格临时目录；手动跑 cargo 时也可以自己把 `TEMP`/`TMP` 指到无空格目录。
- 多 worktree / 多分支并行编译时推荐安装 sccache（系统包管理器或 `cargo install sccache --locked`），并在 `~/.cargo/config.toml` 写入
  `[build]` 下的 `rustc-wrapper = "sccache"`（或 sccache 绝对路径）：所有 worktree 共用同一份 Rust 编译缓存，新 worktree 不再反复冷编，并行构建零锁冲突。

## 3. 一键自检与提交钩子

```sh
python scripts/check.py            # 卫生 + 许可 + Rust 全量测试 + 扩展测试与构建
python scripts/check.py --fast     # 卫生 + 许可 + cargo check + 扩展
python scripts/check.py --install  # 缺 node_modules 时先 npm ci
```

| 脚本 | 作用 |
|---|---|
| `scripts/hygiene.py` | 扫描全部 git 跟踪文件：本机路径/用户名、密钥与私钥、私人协作链接、禁入目录（含任意层级 `node_modules/`、`.env*`）、>1 MB 大文件、`AGENTS.md` 与 `CLAUDE.md` 是否存在且逐字节一致、版本号是否合法 semver 与 tag 匹配；`--staged` 改为直接扫描 Git 暂存区内容 |
| `scripts/licences.py` | 依据 `Cargo.lock` 与 `extension/package-lock.json` 生成或校验 `THIRD_PARTY.md` |
| `scripts/check.py` | 顺序执行上面两个脚本 + Rust 测试 + 扩展测试与构建 |
| `scripts/release_checklist.py` | 按两个引用之间的改动自动算跨平台必测项（T0/T1/T2）、是否需重编扩展，输出可粘进 GitHub 发版检查单的 Markdown；`--platform` 只出本平台接棒动作，`--json` 给脚本读，`--self-test` 跑规则自测 |
| `scripts/hooks/pre-commit` | opt-in 钩子，提交前用 `hygiene.py --staged` 秒级扫描暂存区 |

启用（推荐）：

```sh
git config core.hooksPath scripts/hooks
```

关闭：`git config --unset core.hooksPath`。

## 4. 公开仓库与本地私有文件

| 类别 | 归属 | 例子 |
|---|---|---|
| 源码、构建与自检脚本 | **公开仓库** | `crates/`、`extension/`、`scripts/`、`tools/` |
| 面向用户的文档 | **公开仓库** | `README*.md`、`docs/CORE-API.md`、`docs/PERFORMANCE-BENCH.md`、`docs/UI-SPEC*.md`、`CONTRIBUTING.md` |
| 第三方许可 | **公开仓库（生成）** | `THIRD_PARTY.md`，由 `scripts/licences.py` 生成 |
| 内部评审/验收记录 | **只放本地** | `reports/`（已 gitignore） |
| 契约草稿与阶段性方案 | **只放本地** | `docs/CONTRACT-*`、`docs/PLAN-*`（已 gitignore） |
| 竞品参考素材 | **只放本地** | `docs/reference/`（已 gitignore） |
| 截图、基准证据、临时库 | **只放本地** | 系统临时目录下的 `fullfold-evidence/` |
| 密钥、证书、环境变量 | **绝不落盘到仓库** | `.env`、`*.pem`、`*.key`、`*.p12` |

`scripts/hygiene.py` 与 CI 会把上表右侧「只放本地 / 绝不落盘」的条目拦下来，误加也会在 PR 里失败。

## 5. 隐私、密钥与用户数据红线

- **不硬编码本机路径**：个人临时目录、私有工作目录、带用户名的绝对路径都不行。测试里用 `std::env::temp_dir()`、`/tmp` 或系统通用目录；示例用户一律用 `alice` / `bob` / `example` 之类匿名占位。
- **不提交任何密钥或凭据**：API Key、token、私钥、证书、配对码、浏览器导出文件都不行。怀疑泄露时先在对应平台吊销，再清理 git 历史。
- **不提交私人协作链接**：飞书、Notion 等内部文档链接属于工作资料，不属于公开仓库。
- **不读写用户真实数据**：测试、基准、手工验证必须把 `APPDATA` / `LOCALAPPDATA` / `HOME` 指向隔离目录；禁止触碰用户真实图库与正式设置目录。
- 发现仓库里已有的历史泄露，请在 PR 描述里说明，不要只做 `git rm` 了事。

## 6. 第三方许可

`THIRD_PARTY.md` 是从锁文件生成的清单，**不要手改**：

```sh
python scripts/licences.py          # 依赖变化后重新生成
python scripts/licences.py --check  # CI 校验是否最新
```

新增依赖时：

1. 确认许可证与项目（MIT）兼容；
2. 更新 `Cargo.lock` / `extension/package-lock.json` 并提交；
3. 重新生成 `THIRD_PARTY.md`，与依赖变更放在同一个提交里。

随应用分发的 KaTeX 字体、应用图标与截图在 `THIRD_PARTY.md` 的「随应用分发的字体与素材」一节说明。

## 7. 双设备协同开发与三端发版流程

两台电脑分工：**设备 A** 写代码并自测，**云端三端 CI** 做编译与测试兜底，**设备 B** 在另一台机器补测平台差异，最后一起过发版总闸。
**验收记录只写在 GitHub 发版检查单 Issue 里，不提交进 git 仓库。**

### 7.1 四步闭环

1. **设备 A：开发自检与交棒**
   - `python scripts/check.py` 全绿；
   - 本机隔离库真机验（配置目录指向临时目录，不碰真实图库）；
   - 生成检查单：`python scripts/release_checklist.py --version v<版本>`，把输出粘进 Issue（模板见 `.github/ISSUE_TEMPLATE/release-checklist.md`），勾掉已测项、写清未覆盖项。
2. **云端三端 CI**：PR 上 `hygiene-and-extension` 与 `rust (ubuntu-22.04 / windows-2022 / macos-15)` 全绿，这是跨平台的最低保证。
3. **设备 B：拉代码补测与回勾**
   - 拉取分支，先跑 `python scripts/release_checklist.py --platform <windows|macos|linux>` 看本平台要测什么；
   - **只要改过 `extension/**` 或本地桥：先 `cd extension && npm ci && npm run build`，再到浏览器扩展管理页点刷新**，否则测到的是旧版插件；
   - 一律用隔离库与隔离配置目录（`APPDATA` / `LOCALAPPDATA` / `HOME` 指向临时目录）；
   - 测完回 Issue 勾选本平台条目并写明结果（公开 Issue 若附截图或日志片段须脱敏，不含本机路径与真实库数据）；发现平台坑修完回推后，只补测受影响项。
4. **发版总闸与双端抽查**：4 条红线全部满足才打 tag 发版，发版后双端抽查安装包。

### 7.2 风险分层（T0 / T1 / T2）

| 等级 | 覆盖的改动 | 必须做什么 |
|---|---|---|
| **T0** | `docs/**`、`README*.md`、`CONTRIBUTING.md`、`AGENTS.md`/`CLAUDE.md`、`THIRD_PARTY.md`、`LICENSE*`、`scripts/hygiene.py`、`scripts/licences.py`、`scripts/release_checklist.py`、`.github/ISSUE_TEMPLATE/**`、`crates/*/tests/**`、`extension/test/**` | 云端三端 CI 全绿即可，设备 B 免手工真机复测 |
| **T1** | 其余源码与资源（含新文件兜底） | 本平台 2 分钟快检，并把触发文件对应的功能过一遍 |
| **T2** | 七个平台原生高危面：内嵌网页快照、窗口外观与浮层、输入法与快捷键/剪贴板/拖拽、Quiet 导出与含空格中文路径、大图缓存与滚动性能、应用内更新与打包依赖、本地桥与扩展联调 | 双端真机逐条打勾，缺一条不过总闸 |

整体等级取改动文件里的最高值；判定与必测项一律以 `scripts/release_checklist.py` 的输出为准，不要凭感觉缩小范围。

### 7.3 发版前 4 条硬红线

1. 云端三端 CI 全绿（`hygiene-and-extension` + 三个平台的 Rust 矩阵）；
2. GitHub 发版检查单里双端必测项全部勾选，并写明验证结论（公开 Issue 附截图或日志片段须脱敏）；
3. `python scripts/hygiene.py --tag v<版本>` 与 `python scripts/check.py` 全过；
4. 获得维护者明确同意后，才执行打 tag 与推送发布。

发版完成后，在双端抽查对应安装包：能安装/解压启动，随包 `fullfold-cli` 可执行，`SHA256SUMS.txt` 与产物一致。

### 7.4 产物与版本

- `Cargo.toml` 的 `workspace.package.version` 必须与 tag 一致（`hygiene.py --tag` 强校验）；扩展与技能包按自身变更 bump，门禁只校验 semver。
- 产物：macOS `arm64` + `x86_64` 两个 dmg（内含 `fullfold-cli`）、Windows x64 zip、Linux x86_64 tar.gz、扩展 zip。
- 发布由 `.github/workflows/release.yml` 驱动，卫生检查与三端构建全部成功才发布 Release；打 tag 由维护者执行。

## 8. 提交约定

- 提交信息用简短祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` / `chore:` 前缀；一次提交只做一件事。
- 提交前确认 `git status` 干净：没有日志、临时库、截图、基准结果、`node_modules`、`dist/`。
- 行为变更在 PR 里附上：跑过的命令、基准前后对比、必要的截图（仓库外路径即可）。
- 修改 `AGENTS.md` 时必须同步 `CLAUDE.md`（卫生门禁会逐字节比对）。
