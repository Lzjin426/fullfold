<h1 align="center">Fullfold</h1>

<p align="center">
  <b>又快又克制的本地网页剪藏与视觉图库，就放在你自己的电脑上。</b><br>
  用 Rust + GPUI 原生绘制：三栏网页剪藏与划词批注、独立视觉图库、反防盗链浏览器扩展，以及一键导出到 Quiet 富文本文档。
</p>

<p align="center">
  <a href="README.md">English</a> · 简体中文
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="支持 macOS、Windows 和 Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="使用 Rust 和 GPUI 构建">
  <img src="https://img.shields.io/badge/extension-Chrome%20%7C%20Edge%20%7C%20Arc%20MV3-2f6feb" alt="Chrome、Edge 和 Arc MV3 扩展">
  <img src="https://img.shields.io/badge/status-alpha-orange" alt="Alpha">
</p>

<p align="center">
  <a href="#为什么是-fullfold"><b>为什么是 Fullfold</b></a> ·
  <a href="#功能">功能</a> ·
  <a href="#灵感来源与致谢">灵感与致谢</a> ·
  <a href="#快速开始"><b>快速开始</b></a> ·
  <a href="#路线图">路线图</a>
</p>

<!-- 主视觉宣发图槽位：截图后运行 `python3 scripts/frame_showcase.py <窗口截图.png> docs/images/readme-clips.webp` 并取消注释 -->
<!--
<p align="center">
  <img src="docs/images/readme-clips.webp" width="100%" alt="Fullfold 三栏网页剪藏主界面：macOS 液态玻璃侧栏、大封面卡片流与带悬浮划词标注条的 Markdown 阅读器。">
</p>
-->

> [!NOTE]
> Fullfold 目前处于早期活跃迭代阶段。所有剪藏与图片均以清晰可读的本地文件夹保存（`item.json` + Markdown + 离线快照 + 原图），无账号、无云端绑定、无订阅。

## 为什么是 Fullfold

**📁 剪藏和素材，就是普通本地文件。** 不需要账号，不需要云端订阅，也不需要 Docker。每篇剪藏都安静躺在按日期归档的本地目录里（`files/content.md`、`files/snapshot.html`、`files/inline/*` 和 `item.json`），配合本地 SQLite FTS5 全文索引实现毫秒检索。用 iCloud、Git 或 Syncthing 随便同步；哪天不用 Fullfold 了，文章和原图都在原地。

**⚡ Rust + GPUI 原生绘制，搭配 macOS 液态玻璃。** 整个界面由 Rust 和 [GPUI](https://www.gpui.rs/) 直接 GPU 渲染，没有 Electron，也没有 WebView 壳子。在 macOS 上，下沉式液态玻璃侧栏柔和透出桌面壁纸色彩，而正文阅读区与图库画布保持高对比纯净底色，通透且不干扰阅读。

**✨ 网页剪藏与视觉图库，一套工具两种空间。** 读文章和看图灵感是两种完全不同的心智模式。Fullfold 将「剪藏」与「图库」的文件夹和标签彻底隔离，配套浏览器扩展在页面真实上下文内反防盗链抓取图文，整理消化后还能一键导出为 [Quiet](https://github.com/s1dashu/quiet-md) 富文本文档。

## 功能

### 收

<!--
<p align="center">
  <img src="docs/images/readme-extension.webp" width="100%" alt="Fullfold 捕获扩展基于活 DOM 运行 Defuddle 提取正文，并在设置中通过 6 位配对码完成连接。">
</p>
-->

- **活 DOM 原生正文提取**：配套 Chrome / Edge / Arc MV3 扩展直接在目标标签页隔离世界运行浏览器版 [Defuddle](https://github.com/kepano/defuddle)（对齐 Obsidian Web Clipper 架构），保留真实计算样式、`styleSheets`、数学公式、代码块与 X / Twitter 长推，并自动修复 Flex 布局 + 网页翻译导致的破碎断行。
- **反防盗链原图本地化**：在浏览器登录态内直拉图片，自动补齐微信公众号、X / Twitter、知乎、小红书 Referer，并将 AVIF / HEIC / SVG 转为通用 PNG 持久化到本地，告别外链失效破图。
- **顺手即存**：在 Fullfold 按 `⌘,` 打开「设置 → 浏览器扩展」复制 6 位配对码即可完成连接；支持弹窗、右键菜单与 `Alt+Shift+S` 一键剪藏，桌面端未启动时自动进离线队列补传。

### 读

- **三栏可拖宽阅读**：液态玻璃侧栏 + 紧凑大封面文章流 + 常驻 Markdown 阅读器，分栏线可自由拖动并记住宽度，支持极简 5 项系统导航（收件箱 / 全部 / 未分类 / 归档 / 回收站）。
- **零抖动悬浮划词高亮与批注**：在正文拖选文字即弹出双层紧凑悬浮胶囊（5 色高亮、写批注、复制），完全不挤压正文版面；右侧批注抽屉支持一键定位回原文，高亮与批注同步进入全文搜索。
- **专注排版控制**：支持 `⌘+` / `⌘-` / `⌘0` 快捷缩放字号，或在「设置 → 阅读器」集中调节字号、行距与版心宽度并即时预览；按 `O` 跳回原网页，支持查看离线 `snapshot.html` 与双格式复制（Markdown + HTML）。

### 藏

<!--
<p align="center">
  <img src="docs/images/readme-gallery.webp" width="100%" alt="Fullfold 视觉图库瀑布流视图：悬浮玻璃工具栏、12 色主色筛选与右侧 EXIF 检查器。">
</p>
-->

- **彻底隔离的视觉图库空间**：与网页剪藏各自拥有独立的文件夹与标签体系，互不污染。
- **高效看图与整理**：支持瀑布流 / 等高行 / 列表视图、缩略图密度平滑缩放、12 色主色筛选、格式筛选、EXIF 与色板检查器、空格高清灯箱缩放预览，以及从 Finder 或应用内直接拖拽归类。

### 连

- **一键导出到 Quiet.md 富文本文档**：自动检测本机 `quiet` CLI，支持跨库搜索或新建 Quiet 子文件夹、选择是否附带划词高亮与批注；自动规范化同行多图、链接包图及含空格/括号的本地图片路径，稳定生成原生 `.xml` + `.assets/` 文档。
- **统一设置面板（`⌘,`）**：集中管理浏览器扩展配对、浅色 / 深色 / 跟随系统主题、阅读器排版预览、Quiet CLI 默认目标以及本地库切换。

## 灵感来源与致谢

Fullfold 的产品形态与交互细节参考并致敬了以下优秀软件与开源项目：

- **[Resurf](https://resurf.so/)** — 参照了它的视觉气质、全出血画布、悬浮胶囊工具栏与本地优先灵感库体验。
- **[Cubox](https://cubox.pro/)** — 参照了它的收件箱先收后理工作流、三栏网页剪藏阅读、紧凑封面卡片与悬浮划词高亮批注体验。
- **[Momento](https://github.com/Seaony/Momento)**（基于 MyGo 开发的本地图片库，MIT）— 参照了它的本地视觉素材库交互规范、克制动效节奏与整理范式。
- **[Quiet](https://github.com/s1dashu/quiet-md)** — 同为 Rust + GPUI 的本地笔记软件，启发了我们的液态玻璃下沉式侧栏与文档表达方式，也是 Fullfold 原生支持的富文本导出目标。
- **[Defuddle](https://github.com/kepano/defuddle)**（MIT）— 为浏览器扩展提供高质量的活 DOM 正文提取能力。

## 快速开始

### 1. 运行桌面应用

```bash
# 开发运行
cargo run -p fullfold-app

# 正式构建
cargo build --release -p fullfold-app
```

### 2. 构建并加载浏览器扩展

```bash
cd extension
npm install
npm run build
```

1. 在 Chrome / Edge / Arc 打开 `chrome://extensions` 并开启「开发者模式」。
2. 点击「加载已解压的扩展程序」，选择本项目的 `extension/dist` 目录。
3. 在 Fullfold 按 **`⌘,`**（或点击侧栏左下角 **⚙** 按钮）进入「设置 → 浏览器扩展」，复制 6 位配对码填入扩展弹窗即可完成配对。

### 3. 运行测试

```bash
cargo test --workspace
cd extension && npm test
```

## 项目结构

```text
crates/
  core/       # fullfold-core：本地文件存储、SQLite FTS5 全文索引、缩略图、Quiet 导出
  bridge/     # fullfold-bridge：127.0.0.1 本地 HTTP 桥接与 6 位配对码认证
  app/        # fullfold-app：Rust + GPUI 跨平台原生桌面端（二进制名 fullfold）
extension/    # Chrome / Edge / Arc MV3 捕获扩展（活 DOM defuddle/full + 反防盗链抓取）
scripts/      # 宣发图合成脚本（frame_showcase.py，基于壁纸生成 Quiet 风格 .webp 展示图）
```

## 路线图

- [x] 网页剪藏三栏阅读、零抖动 5 色悬浮划词高亮与批注
- [x] 独立视觉图库（瀑布流 / 等高行 / 列表、12 色主色与 EXIF 筛选、灯箱预览）
- [x] 活 DOM `defuddle/full` MV3 浏览器扩展与反防盗链图片本地化
- [x] Quiet.md CLI 富文本文档一键导入（`.xml` + `.assets/`）
- [x] 统一设置面板（`⌘,`）、内置扩展配对与 macOS 液态玻璃侧栏
- [ ] macOS `.dmg` 与 Windows 安装包自动构建发布
- [ ] 完整样式离线网页归档模式（可选自包含视觉快照）
- [ ] 智能筛选视图与多级嵌套标签
