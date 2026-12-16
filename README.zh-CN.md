<h1 align="center">Fullfold</h1>

<p align="center">
  <b>又快又克制的本地网页剪藏与视觉图库，就放在你自己的电脑上。</b><br>
  用 Rust + GPUI 原生绘制：三栏网页剪藏与划词批注、独立视觉图库、反防盗链浏览器扩展，以及一键导出到 Quiet 富文本文档。
</p>

<p align="center">
  <a href="https://fullfold.xyz"><b>官网与在线体验</b></a> ·
  <a href="README.md">English</a> · 简体中文
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="支持 macOS、Windows 和 Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="使用 Rust 和 GPUI 构建">
  <img src="https://img.shields.io/badge/extension-Chrome%20%7C%20Edge%20%7C%20Arc%20MV3-2f6feb" alt="Chrome、Edge 和 Arc MV3 扩展">
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Alpha">
  <img src="https://img.shields.io/badge/license-GPLv3-blue" alt="开源协议：GPLv3">
</p>

<p align="center">
  <a href="#为什么是-fullfold"><b>为什么是 Fullfold</b></a> ·
  <a href="#功能">功能</a> ·
  <a href="#性能基准"><b>性能基准</b></a> ·
  <a href="#灵感来源与致谢">灵感与致谢</a> ·
  <a href="#快速开始"><b>快速开始</b></a>
</p>

<p align="center">
  <img src="docs/images/readme-clips.webp" width="100%" alt="Fullfold 三栏网页剪藏主界面：macOS 原生液态玻璃侧栏、大封面卡片流与带划词高亮的 Markdown 阅读器。">
</p>

> [!NOTE]
> Fullfold 目前处于早期活跃迭代阶段。所有剪藏与图片均以清晰可读的本地文件夹保存（`item.json` + Markdown + 离线快照 + 原图），无账号、无云端绑定、无订阅。

## 为什么是 Fullfold

**📁 剪藏和素材，就是普通本地文件。** 不需要账号，不需要云端订阅，也不需要 Docker。每篇剪藏都安静躺在按日期归档的本地目录里（`files/content.md`、`files/snapshot.html`、`files/inline/*` 和 `item.json`），配合本地 SQLite FTS5 全文索引实现毫秒检索。用 iCloud、Git 或 Syncthing 随便同步；哪天不用 Fullfold 了，文章和原图都在原地。

**⚡ Rust + GPUI 原生绘制，搭配 macOS 液态玻璃。** 整个界面由 Rust 和 [GPUI](https://www.gpui.rs/) 直接 GPU 渲染，没有 Electron，也没有 WebView 壳子。在 macOS 上，下沉式液态玻璃侧栏柔和透出桌面壁纸色彩，而正文阅读区与图库画布保持高对比纯净底色，通透且不干扰阅读。

**✨ 网页剪藏与视觉图库，一套工具两种空间。** 读文章和看图灵感是两种完全不同的心智模式。Fullfold 将「剪藏」与「图库」的文件夹和标签彻底隔离，配套浏览器扩展在页面真实上下文内反防盗链抓取图文，整理消化后还能一键导出为 [Quiet](https://github.com/s1dashu/quiet-md) 富文本文档。

## 功能

### 收

- **活 DOM 原生正文提取**：配套 Chrome / Edge / Arc MV3 扩展直接在目标标签页隔离世界运行浏览器版 [Defuddle](https://github.com/kepano/defuddle)（对齐 Obsidian Web Clipper 架构），保留真实计算样式、`styleSheets`、数学公式、代码块与 X / Twitter 长推，并自动修复 Flex 布局 + 网页翻译导致的破碎断行。
- **反防盗链原图本地化**：在浏览器登录态内直拉图片，自动补齐微信公众号、X / Twitter、知乎、小红书、微博、Pinterest Referer，并将 AVIF / HEIC / SVG 转为通用 PNG 持久化到本地，告别外链失效破图。
- **深度适配站点**：知乎问题/回答/专栏、微博详情页、Pinterest 图钉与图板、少数派、掘金、CSDN 与飞书文档各有专属提取器，正文、高清原图与离线快照一并带回。
- **站点图标与更多格式**：剪藏时自动记录站点图标，显示在卡片与信息栏；内联 SVG 在剪藏时栅格化，SVG / TIFF / BMP / ICO 原图入库并附 PNG 派生图。
- **顺手即存**：在 Fullfold 按 `Cmd+,`（macOS）或 `Ctrl+,`（Windows）打开「设置 → 浏览器扩展」复制 6 位配对码即可完成连接；支持弹窗、右键菜单与 `Alt+Shift+S` 一键剪藏，桌面端未启动时自动进离线队列补传。

### 读

- **三栏可拖宽阅读**：macOS 液态玻璃 / Windows 11 22H2+ 原生 Acrylic 侧栏 + 紧凑大封面文章流 + 常驻 Markdown 阅读器，分栏线可自由拖动并记住宽度，支持极简系统导航（收件箱 / 全部 / 归档，回收站固定在底部）。
- **纯净阅读与原生内嵌网页快照**：纯净正文内置 KaTeX 行内/块级数学公式排版；顶部一键切到原生内嵌「网页快照」（macOS `WKWebView` / Windows `WebView2`），懒加载并在切回纯净阅读后自动回收内存，打开菜单/浮层自动冻结帧垫底不闪白。
- **零抖动悬浮划词高亮与批注**：在正文拖选文字即弹出双层紧凑悬浮胶囊（5 色高亮、写批注、复制），完全不挤压正文版面；右侧批注抽屉支持一键定位回原文，高亮与批注同步进入全文搜索。
- **专注排版控制**：支持 `Cmd/Ctrl +` / `-` / `0` 快捷缩放字号，或在「设置 → 阅读器」集中调节字号、行距与版心宽度并即时预览；按 `O` 跳回原网页，支持双格式复制（Markdown + HTML）。
- **长文滚动不跳页**：正文按剪藏时记录的图片尺寸预留版位，图片解码完成也不会顶动文字与滚动位置。

### 藏

<p align="center">
  <img src="docs/images/readme-gallery.webp" width="100%" alt="Fullfold 视觉图库瀑布流视图：macOS 原生液态玻璃侧栏、悬浮玻璃工具栏与右侧主色板/EXIF 检查器。">
</p>

- **彻底隔离的视觉图库空间**：与网页剪藏各自拥有独立的文件夹与标签体系，互不污染。
- **高效看图与整理**：支持瀑布流 / 等高行 / 列表视图、缩略图密度平滑缩放、12 色主色筛选、格式筛选、EXIF 与色板检查器、空格高清灯箱缩放预览，以及从 Finder 或应用内直接拖拽归类。

### 连

- **一键导出到 Quiet.md 富文本文档**：自动检测本机 `quiet` CLI，支持跨库搜索或新建 Quiet 子文件夹、选择是否附带划词高亮与批注；自动规范化同行多图、链接包图及含空格/括号的本地图片路径，稳定生成原生 `.xml` + `.assets/` 文档。
- **自带 `fullfold-cli` 与 AI Skill**：安装包内置命令行工具，无需启动界面即可检索、阅读、导入、打标签与导出到 Quiet，方便直接接入 AI Agent 工作流。
- **统一设置面板（`Cmd+,` / `Ctrl+,`）与自动更新**：集中管理浏览器扩展配对、透明玻璃开关、浅色 / 深色 / 跟随系统主题、阅读器排版预览、CLI 总开关以及带 SHA-256 校验的应用内更新。

## 性能基准

在可复现的 **10,000 条图文混合库**（5,000 张真实 JPEG + 5,000 篇带划词高亮的剪藏文章，含 200 KB 长文）上，使用真实前台窗口连续滚动实测：

| 场景（10,000 条混合库） | macOS（Apple M5，120 Hz） | Windows 11（i5-14600KF，144 Hz） |
|---|---:|---:|
| ⚡ 热启动到内容就绪（`READY`） | **232 ms**（首帧 156 ms） | **602 ms**（首帧 166 ms） |
| 🔍 类型 / 标签 / 文件夹筛选（P50） | **1.6 – 5.2 ms** | **3.5 – 8.2 ms** |
| 📄 深度分页（全库 92% 偏移，P50） | **6.0 ms**（图库 **2.9 ms**） | **10.6 ms**（图库 **5.6 ms**） |
| 🔎 中文全文检索（FTS5，P50） | **15.7 ms**（命中 5,426 条） | **27.1 ms**（命中 5,426 条） |
| 📖 200 KB 长文连续滚动（P50 / P95） | **8.33 ms / 8.56 ms** | **7.06 ms / 14.04 ms** |
| 🖼️ 4,884 张图库瀑布流滚动（P50 / 内存峰值） | **8.33 ms / 221 MB** | **7.00 ms / 449 MB** |
| 📥 单篇 1 MB Markdown 入库 + 索引 | **48 ms** | **38 ms** |

| | |
|---|---|
| macOS 安装包（`.dmg`，ULMO 压缩） | ~16 MB（Apple Silicon `15.9 MB` / Intel `18.3 MB`） |
| Windows 安装程序（`.exe`）/ 便携包（`.zip`） | `17.3 MB` / `22.4 MB` |
| 运行时 | Rust + GPUI 原生绘制，零 Electron；网页快照按需懒加载、空闲自动回收 |

<sub>macOS：Apple M5 / 24 GiB，macOS 27.3，120 Hz Liquid Retina XDR（`ri_phys_footprint`）。Windows：i5-14600KF / 34.2 GB / RTX 4060，144 Hz（`PrivateUsage`）。完整口径、全部 16 项查询数据与一键复现脚本（`python3 tools/perf/run.py --mode full`）见 [docs/PERFORMANCE-BENCH.md](docs/PERFORMANCE-BENCH.md)。</sub>

## 灵感来源与致谢

Fullfold 的产品形态与交互细节参考并致敬了以下优秀软件与开源项目：

- **[Resurf](https://resurf.so/)** — 参照了它的视觉气质、全出血画布、悬浮胶囊工具栏与本地优先灵感库体验。
- **[Cubox](https://cubox.pro/)** — 参照了它的收件箱先收后理工作流、三栏网页剪藏阅读、紧凑封面卡片与悬浮划词高亮批注体验。
- **[Momento](https://github.com/Seaony/Momento)**（基于 MyGo 开发的本地图片库，MIT）— 参照了它的本地视觉素材库交互规范、克制动效节奏与整理范式。
- **[Quiet](https://github.com/s1dashu/quiet-md)** — 同为 Rust + GPUI 的本地笔记软件，从中学习了很多，也是 Fullfold 原生支持的富文本导出目标。
- **[Defuddle](https://github.com/kepano/defuddle)**（MIT）— 为浏览器扩展提供高质量的活 DOM 正文提取能力。

## 快速开始

### 方式一：从 GitHub Releases 直接下载安装（推荐）

前往 [Fullfold 官网](https://fullfold.xyz) 或 [GitHub Releases](https://github.com/Lzjin426/fullfold/releases) 下载对应安装包：

1. **桌面应用**：
   - **Windows（x64）**：运行 `Fullfold-v*-windows-x64-setup.exe` 一键安装（免管理员权限，自动创建开始菜单与桌面快捷方式，卸载绝不删除本地资料库）；如需免安装也可下载 `Fullfold-v*-windows-x64.zip`。
     > 早期版本在 Windows 上暂未做代码签名，首次运行可能出现 SmartScreen「未知发布者」提示：选择「更多信息 → 仍要运行」即可。
   - **macOS（Apple Silicon / Intel）**：打开 `Fullfold-v*.dmg`，将 **Fullfold** 拖入「应用程序（Applications）」。
     > 早期版本使用本地 ad-hoc 签名（暂未走 Apple 公证），如果首次打开被 macOS 拦截，在终端执行一次：
     > ```bash
     > xattr -cr /Applications/Fullfold.app
     > ```
2. **浏览器扩展（Chrome / Arc / Edge / Brave / Dia / Vivaldi 全系 Chromium 通用）**：
   - 下载并解压 `fullfold-extension-chromium-v*.zip`（无需安装 Node.js）。
   - 打开 `chrome://extensions`（Edge 为 `edge://extensions`，Brave 为 `brave://extensions`），开启右上角「开发者模式」。
   - 点击「加载已解压的扩展程序」，选择解压后的 `fullfold-extension` 文件夹。
3. **配对**：在 Fullfold 按 **`Cmd+,`**（macOS）或 **`Ctrl+,`**（Windows），或点击侧栏左下角 **⚙**，进入「设置 → 浏览器扩展」，复制 6 位配对码粘贴进扩展弹窗即可。

### 方式二：从源码构建

```bash
# 桌面端开发运行 / 正式构建（含随包 CLI）
cargo run --locked -p fullfold-app
cargo build --release --locked -p fullfold-app -p fullfold-cli

# 浏览器扩展构建（产物在 extension/dist）
cd extension && npm ci && npm run build
```

### 运行测试

```bash
cargo test --workspace --locked
cd extension && npm ci && npm test
```

## 项目结构

```text
crates/
  core/       # fullfold-core：本地文件存储、SQLite FTS5 全文索引、缩略图、Quiet 导出
  bridge/     # fullfold-bridge：127.0.0.1 本地 HTTP 桥接与 6 位配对码认证
  app/        # fullfold-app：Rust + GPUI 跨平台原生桌面端（二进制名 fullfold）
  cli/        # fullfold-cli：随包自带命令行工具，供脚本与 AI Agent 调用
  web/        # fullfold-web：wasm32 网页演示入口（复用 fullfold-app 界面）
extension/    # Chrome / Edge / Arc MV3 捕获扩展（活 DOM defuddle/full + 反防盗链抓取）
website/      # 官网下载页与在线演示静态资源
release/      # 发版版本资产登记表（version-assets.json）
tools/perf/   # 可复现万级库性能基准套件（支持 macOS 与 Windows）
scripts/      # 自检门禁、真窗口冒烟与双端打包脚本（用法见 CONTRIBUTING.md）
```

## 隐私与匿名统计

Fullfold 是本地优先应用：你的剪藏、图片、备注、高亮、历史记录与图库路径都只留在本机，没有账号，也不上传云端。为了知道软件是否真的被用起来、把精力花在刀刃上，正式版每天会发一条很小的匿名汇总：

- **统计什么**：本机随机生成的 UUID v4（不绑定硬件、账号、邮箱或授权）、UTC 日期（`YYYY-MM-DD`）、软件版本、操作系统、CPU 架构、界面语言，以及 7 个固定白名单的每日功能次数：打开应用、保存剪藏、保存图片、导出到 Quiet、导出到 Obsidian、打开外部仓库、打开全局搜索。
- **绝不统计什么**：正文内容、标题、备注、高亮、文件路径、网址、搜索词、图片数据、IP 地址（服务端不读取也不存储）、设备标识、用户名，任何能识别你个人的信息。检查更新走 `api.fullfold.xyz/v1/latest.json`（GitHub Releases 的边缘缓存），只带版本 / 系统 / 架构三个请求头，绝不携带随机编号。
- **开发版与测试零上报**：调试构建、Fullfold Dev、单元测试、wasm 网页试玩、CI，以及 devtools / 隔离测试环境都在生成任何本地 ID 或发起请求之前被硬拦截。
- **怎么关**：打开 **设置 → 高级 → 匿名使用统计** 关闭开关，关闭会立即删除本地 `telemetry.json`（随机编号与未发送计数）并取消待发送任务；也可以在启动前设置 `DO_NOT_TRACK=1` 或 `FULLFOLD_NO_TELEMETRY=1`。关闭后就是零请求，不再改变。

服务端代码、数据库结构与自动化测试全部开源在 [`services/telemetry-worker/`](services/telemetry-worker/)，可以逐行核对它接受和存储了什么。

## 最近更新

- **0.1.3**（2026-12-16）：新增独立图片对照窗，浏览器插件升级到 0.2.8（独立编号），剪藏标注系统优化，Mac 版接入 Apple / iCloud 照片，自定义快捷键与全局粘贴，视频下载与播放优化，外部图库加载更快，并修复大图模糊和快看抖动、列表跳动和顶栏重叠、插件截图偏移及误截等问题。
  - **新增独立图片对照窗**：从主图库、外部图库或图片详情拖出单张图片，松手打开置顶对照窗，也能从右键菜单或详情工具栏打开；在 Mac 上按住 ⌥ 再开始拖动，可把原文件复制到其他应用。对照窗支持缩放、平移、适应窗口、按实际大小查看和取消置顶，重复打开同一张图会回到已有窗口。
  - **浏览器插件升级（0.2.8）**：打开插件即可剪藏当前网页、区域截图或挑选本页图片，拖图开关放在这里，文件夹、标签和站点规则收进右上角设置。打开拖图开关后，把网页图片拖进右上角浅蓝描边的「存入 Fullfold」，看到实心蓝和「松开保存」再松手即可；挑图支持高清图和全部图片切换、全选与反选，单次最多 50 张。区域截图可自由框选后复制到剪贴板或存入 Fullfold；保存结果区分已存入、已在库中和结果未确认，遇到授权、剪贴板或插件更新问题给出下一步提示，离线批量保存只重试失败或未确认项，自动重试停止后仍可手动重试。
  - **剪藏标注系统优化**：支持高亮、横线、波浪线三种标注样式和八种颜色，边注与对应原文对齐；纯净阅读和网页快照看到同一条标注，切换模式或文章前先保存正在编辑的批注。正文配图可拖外侧四角在正文宽度的 25% 到 100% 间调整，双击折角恢复默认宽度；网页快照外链用系统浏览器打开并可返回原网页；导出目标目录改为可展开的树状列表，搜索会展开上级文件夹。
  - **Mac 版接入 Apple / iCloud 照片**：查看获准访问的照片和视频，切换「全部照片」与「个人收藏」，云端内容按需加载，浏览不会改动系统相册。
  - **自定义快捷键与全局粘贴**：快捷键按系统显示对应符号，点击即可录入新组合并在冲突时提示；开启全局快捷粘贴后，在其他应用复制的图片或链接可直接存入 Fullfold，唤出搜索和显示或隐藏窗口的快捷键支持范围取决于系统。按 F6 / Shift+F6 在不同区域间移动焦点，按 Tab / Shift+Tab 切换搜索范围且光标留在输入框；点击侧栏文件夹进入对应列表，顶栏显示名称和数量，剪藏区加号直接新建文件夹。
  - **视频下载与播放优化**：封面下方显示下载进度，右下角小圆点汇总状态，失败任务可重试；文章、放大查看和图库视频使用原生播放控件，从放大画面回到文章时从原位置继续播放。外部图库显示视频封面和时长，切换视频或关闭预览时停止上一个视频，窗口被遮挡时推迟加载暂时看不到的视频，确认退出后等待下载任务停止并清理临时文件。
  - **外部图库加载性能优化**：Quiet、Obsidian 和本机文件夹复用近期浏览结果和滚动位置，侧栏先显示上次数量再在后台更新；浏览 Apple 照片时不再逐张查询原件名，其他外部图库再次扫描时未变更的图片复用已读过的尺寸。
  - **修复大图模糊和快看抖动**：高分辨率图片加载时，详情和快看保留正在看的原图；静止画面减少反复解码和重绘，关闭或切图后释放上一张大图占用的内存；限制图片、视频封面和相册预览的缓存占用，应用退到后台后收缩缓存。
  - **修复列表跳动和顶栏重叠**：点击卡片周围空白不再挤窄整列，键盘导航保留可见焦点提示；改善窄窗口下标题、数量和按钮拥挤及新建、重命名、导出弹窗跳位；修正长文滚动时可能导致闪退、同段多条标注显示不全、收起边注仍留刻度的问题，快速切换图库时丢弃上一个图库迟到的结果。
  - **修复插件截图偏移及误截**：按页面缩放比例裁切，中途切换标签页会丢弃这次截图，页面滚动或缩放使原选区失效时提示重新框选；保存结果区分已存入、已在库中和结果未确认，同一张图还在保存时再次拖入会提醒正在处理，不确定来源时不会误截。Mac 单图拖动改用同一张预览，修正快速拖回又拖出时图片偏离鼠标和重影的问题。
- **0.1.2**（2026-12-15）：中英文双语界面、外部仓库只读看图与一键导出到 Obsidian，全局搜索和设置页重做，浏览器插件焕新与自动配对，看图与触控板手感升级，macOS 窗口与视频修复，以及更稳的更新与透明匿名统计。
  - **主要更新**：桌面端与插件中英文双语；按色板浏览 Quiet、Obsidian 与本机文件夹；统一 Quiet 和 Obsidian 导出弹窗并可就地新建子文件夹；极简全局搜索与设置页重构，新增独立「快捷键」页；插件弹窗改版并自动识别本机客户端；空格快看与大图缩放、拖拽、复位更跟手。
  - **修复与平台**：修复 macOS 切后台/最小化透明空框、程序坞唤不回、正文已下载视频点不动与悬停提示重叠；更新检查改经官网中转并自动兜底，新增可在设置中关闭的匿名使用统计，网页试玩更新至 63 张演示图片。
- **0.1.1**（2026-12-14）：重设计顶栏筛选与二维调色板、全界面去重变轻与信息栏同色沉底，以及 Windows 无黑窗与多处遮挡越界修复。
- **0.1.0**（2026-12-14）：正文原位视频剪藏与播放、全局搜索与中文筛选、Quiet 外部仓库图库、阅读与设置中心全面升级，以及全新官网与浏览器在线试玩。
  - 剪藏网页支持正文原位单/多视频秒存与按需极速下载开播，新增 `Cmd/Ctrl+K` 全局搜索、纯净阅读页内查找、Quiet 只读外部仓库图库与一键单向导出。
  - 加固 X 及多平台剪藏质量，统一触控板捏合缩放直出原图，重构五栏设置与网络代理，发布 0.2.6 离线队列扩展，上线 [fullfold.xyz](https://fullfold.xyz) 与网页在线试玩。
- **0.0.5**（2026-12-12）：七站深度剪藏、站点图标、更多图片格式，以及营销页剪藏质量专项修复。
  - 知乎、微博、Pinterest、少数派、掘金、CSDN 与飞书文档支持正文、原图与离线快照；采集站点图标，支持 SVG / TIFF / BMP / ICO 派生，单篇图片上限提至 500 张。
  - 长文图片按尺寸预留版位防跳动，补回营销页主视觉并过滤假界面占位图，统一全应用排印字号阶梯。
- **0.0.4**（2026-12-11）：侧栏胶囊化自动更新、阅读目录刻度条、卡片拖拽幽灵、Quiet 导出弹窗与扩展弹窗改版，以及图库框选多选。
  - 更新入口移到侧栏底部胶囊：下载校验、静默安装并自动重启，失败落盘不再无限重试；阅读器新增 Notion 式目录刻度条。
  - 图库可拖框多选，Unsplash 记录相机参数，扩展弹窗改为中性灰新外观，Quiet 导出支持文件夹搜索与高亮包含。
- **0.0.3**（2026-12-11）：多平台剪藏、Quiet 四色高亮、图库快看与内嵌详情、开发版/正式版彻底分家，外加一轮界面与稳定性打磨。
  - X / 小红书 / B 站 / 公众号取回完整正文、原图与离线快照；空格速看、双击详情，超大原图先出低清首帧再补高清。
  - Quiet 四色高亮与批注落到对应段落；侧栏收为收件箱/全部/归档，Windows 新增一键安装向导。
- **0.0.2**（2026-12-08）：阅读区网页快照、Windows 半透明侧栏、公式排版、随包命令行与 AI 技能包，外加一整轮界面与更新体验打磨。
- **0.0.1**（2026-12-04）：首个公开版本：Rust + GPUI 原生三栏剪藏与视觉图库、浏览器捕获插件、Quiet 导出，以及 macOS / Windows / Linux 安装包。

每个版本的完整说明见 [Releases](https://github.com/Lzjin426/fullfold/releases)。

## 开源协议

Fullfold 采用 [GNU GPLv3](LICENSE) 协议开源。
