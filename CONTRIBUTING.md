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
- 平台相关代码必须用 `cfg(target_os = ...)` 收口：Windows 走 WebView2，macOS 走 WKWebView，Linux 编译成安全空桩。
- Windows 上如果 `%TEMP%` 含空格，`scripts/check.py` 会自动给子进程换一个无空格临时目录；手动跑 cargo 时也可以自己把 `TEMP`/`TMP` 指到无空格目录。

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

## 7. 三端发版检查清单

发版由 `.github/workflows/release.yml` 驱动，**卫生检查与三端构建必须全部成功才会发布 Release**。

1. 版本号：`Cargo.toml` 的 `workspace.package.version` **必须与 tag 完全一致**（`scripts/hygiene.py --tag v<版本>` 强校验，不一致直接失败）；浏览器扩展（`extension/public/manifest.json`、`extension/package.json`）与技能包（`skills/fullfold/version.json`）各自按自身变更决定是否跟着 bump，门禁只校验它们是否为合法 semver。
2. 本地自检：
   ```sh
   python scripts/hygiene.py --tag v<版本>
   python scripts/check.py
   ```
3. 扩展打包：`npm ci && npm test && npm run build` 后由 CI 生成 `fullfold-extension-chromium-<tag>.zip`。
4. 桌面端产物（CI 三端并行）：macOS `arm64` + `x86_64` 两个 dmg（内含 `fullfold-cli`）、Windows x64 zip、Linux x86_64 tar.gz。
5. 打 tag 触发发布：`git tag v<版本> && git push origin v<版本>`（仅维护者）。
6. 发布后抽查：每个包都能安装/解压启动，`fullfold-cli` 在包内可执行，`SHA256SUMS.txt` 与产物一致。

## 8. 提交约定

- 提交信息用简短祈使句，必要时加 `feat:` / `fix:` / `docs:` / `perf:` / `chore:` 前缀；一次提交只做一件事。
- 提交前确认 `git status` 干净：没有日志、临时库、截图、基准结果、`node_modules`、`dist/`。
- 行为变更在 PR 里附上：跑过的命令、基准前后对比、必要的截图（仓库外路径即可）。
- 修改 `AGENTS.md` 时必须同步 `CLAUDE.md`（卫生门禁会逐字节比对）。
