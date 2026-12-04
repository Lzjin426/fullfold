# Fullfold

本地优先的网页剪藏与视觉图库桌面应用（Rust + GPUI），无订阅、无云端、无 Docker，所有数据以清晰可读的本地文件夹（`item.json` + Markdown + 原图）保存。

## 核心特性

### 网页剪藏（Cubox 风格三栏阅读）
- **三栏可拖宽布局**：侧栏导航 + 紧凑大封面文章流 + 常驻沉浸阅读器，分隔线均可鼠标拖动并记住宽度。
- **反防盗链稳定抓取**：配套 Chrome / Edge MV3 扩展在浏览器上下文内直拉图片（自动补齐微信公众号、X / Twitter、知乎、小红书 Referer 并转码 AVIF/HEIC/SVG 为 PNG），本地持久化保存不破图；支持 X 推文长串提取、`Alt+Shift+S` 一键剪藏、右键菜单与离线补传队列。
- **划词高亮与批注**：正文内拖选文字弹出 Cubox 风格零抖动双层悬浮标注条（5 色高亮、批注、复制），支持右侧批注抽屉定位跳转与全文搜索。
- **高频阅读体验**：字号/行距/版宽调节、代码语法高亮、一键跳回原网页（`O`）、查看离线快照 `snapshot.html`、双格式剪贴板复制（Markdown + HTML）。
- **Quiet.md CLI 导出**：直接调用本机 `quiet` CLI 选择库与多级文件夹（支持搜索、新建子文件夹、附带高亮批注），导出为 Quiet 富文本文档（`.xml` + `.assets/`）。

### 视觉图库（独立空间）
- 与网页剪藏彻底分离：**文件夹与标签各自独立**，互不干扰。
- 支持瀑布流 / 等高行 / 列表视图、缩略图密度缩放、12 色主色筛选、格式筛选、EXIF 查看、空格高清灯箱预览与拖拽归类。

## 目录结构

```text
crates/
  core/       # fullfold-core：本地存储、SQLite FTS5 全文索引、缩略图、Quiet 导出
  bridge/     # fullfold-bridge：127.0.0.1 本地 HTTP 桥接与 6 位配对码认证
  app/        # fullfold-app：GPUI 跨平台桌面界面（二进制名 fullfold）
extension/    # Chrome / Edge MV3 浏览器捕获扩展
```

## 快速开始

### 1. 运行桌面应用

```bash
# 开发运行
cargo run -p fullfold-app

# 正式构建
cargo build --release -p fullfold-app
```

### 2. 加载浏览器扩展

```bash
cd extension
npm install
npm run build
```

打开浏览器 `chrome://extensions`（开启开发者模式）→ 加载已解压的扩展程序 → 选择 `extension/dist` 目录；在 Fullfold 顶部 `ⓘ` →「浏览器扩展配对」获取 6 位配对码完成连接。

### 3. 运行测试

```bash
cargo test --workspace
cd extension && npm test
```
