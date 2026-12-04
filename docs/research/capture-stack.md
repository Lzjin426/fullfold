# 捕获栈调研：浏览器扩展、正文解析、原生阅读

> 时间：2026-12-03。只做调研与选型，不含实现。
> 目标：把「网页里的图 / 整页文章」收进本地库；库仍是文件夹，不上服务端。

## 一句话结论

扩展在**浏览器里**用 **Defuddle** 提取正文，图片交给**桌面端下载**（绕开 CORS），
通过 **127.0.0.1 + token** 的本地桥送进收件箱；文章存 **Markdown + 本地图片**，
用**已经躺在依赖里的** `gpui-component` `TextView::markdown` 原生阅读。
不学 Karakeep/Linkwarden 的服务端无头浏览器，也不引入 AGPL 代码。

## 候选对比

| 项目 | 规模 | 许可 | 它怎么做的 | 我们能拿什么 | 不能拿什么 |
|---|---|---|---|---|---|
| [Karakeep](https://github.com/karakeep-app/karakeep)（原 Hoarder） | 31.0k | AGPL-3.0 | 扩展只提交 URL；服务端无头 Chrome 抓取、解析、生成预览图 | 数据模型（书签/标签/全文搜索）、扩展交互 | 服务端抓取与 AGPL 代码 |
| [Linkwarden](https://github.com/linkwarden/linkwarden) | 20.6k | AGPL-3.0 | 服务端排队归档网页；扩展可上传当前页截图（登录后内容） | 「登录态页面用截图兜底」的思路 | 服务端归档、AGPL 代码 |
| [wallabag](https://github.com/wallabag/wallabag) | 13.1k | MIT | 服务端提取正文供稍后读，扩展只提交 URL | 阅读排版与正文清洗的经验 | PHP 服务端形态 |
| [Omnivore](https://github.com/omnivore-app/omnivore) | 16.4k | AGPL-3.0 | 扩展 + 阅读器 + 服务端解析 | 扩展与阅读器分工 | AGPL、服务端依赖 |
| [Obsidian Web Clipper](https://github.com/obsidianmd/obsidian-clipper) | 5.8k | MIT | **客户端**用 Defuddle 提取，模板拼 Markdown，经 `obsidian://` 交给桌面端 | 最贴近我们的架构：客户端提取、模板变量、Markdown 落地 | URI 交接方式（我们改用本地 HTTP） |
| [Joplin Web Clipper](https://joplinapp.org/help/apps/clipper/) | — | AGPL（Joplin） | 桌面端起 **localhost HTTP** 服务，扩展直接连 | 本地桥的成熟做法（token/端口发现） | 代码 |
| [Mozilla Readability](https://github.com/mozilla/readability) | 11.6k | Apache-2.0 | 经典正文提取，规则稳定 | Defuddle 失败时的兜底 | — |
| [Defuddle](https://github.com/kepano/defuddle) | 10.3k | MIT | 新一代正文提取，Obsidian Clipper 同款，输出干净 HTML/Markdown | **首选提取器** | — |
| [trafilatura](https://github.com/adbar/trafilatura) | 7.3k | Apache-2.0 | 准确率口碑最好，Python | 评测基准与规则参考 | 不能在扩展里跑，不引 Python 侧车 |
| [SingleFile](https://github.com/gildas-lormeau/SingleFile) | 23.1k | AGPL-3.0 | 整页 HTML 单文件归档 | 「整页快照」的产品形态 | AGPL，不能进 MIT 仓库 |
| [Media Bulk Downloads](https://github.com/mralaminahamed/media-bulk-downloads) / [Image Harvest](https://github.com/zbw-zbw/image-harvest) | 小 | 未核 | 批量抓 `srcset`、懒加载、`background-image` | 取「最大可用原图」的规则 | 代码质量未评估 |

星数与许可来自 GitHub API（2026-12-03），会变。

## 推荐架构

```
网页 (Chrome/Edge)
  └─ 扩展 (MV3 + TS)
       ├─ 图片模式：右键 / 悬浮按钮 / 整页批量选择
       │    └─ 收集 srcset 最大图、懒加载 data-src、background-image
       └─ 文章模式：Defuddle 提取 → Markdown + 元数据 + 文中图 URL
            │  POST 127.0.0.1:<port>/capture   （Bearer token，仅本机）
            ▼
  tuxia 桌面端（Rust）
       ├─ 校验 token，落进收件箱（status=inbox）
       ├─ 下载图片（桌面端无 CORS；扩展可附带 Cookie 提示，默认不带）
       ├─ 重写 Markdown 图片引用为本地文件
       ├─ 去重：图片按内容 sha256；文章按 URL + 正文哈希
       └─ 索引：标题/正文/标签进搜索
```

### 为什么扩展端解析

- 页面只有浏览器能完整拿到（登录态、懒加载、动态渲染）。
- 服务端无头浏览器是 Karakeep/Linkwarden 的选择，但我们要「无服务端、库即文件夹」，多一个后台服务就多一套部署与隐私面。
- 客户端提取已有成熟先例（Obsidian Web Clipper，MIT）。

### 为什么图片由桌面端下载

- 扩展 fetch 跨域图片受 CORS 与防盗链限制；桌面端是普通 HTTP 客户端，限制少。
- 扩展只传 URL 与页面上下文，字节不经过扩展，降低权限与内存压力。
- 失败时降级：保留远程 URL，检查器里标「图片未本地化」。

### 文章怎么读

- 存 `content.md` + `files/inline/*` 本地图片，不存整页 HTML。
- 用 `gpui-component 0.12` 的 `TextView::markdown`（Apache-2.0，已是现有依赖）做原生阅读；图片走本地文件。
- 兜底：右键「用浏览器打开原文」。
- 不引 SingleFile（AGPL）；「整页快照」若以后要做，单独评估。

## 数据模型草案

- `Item.kind`: `image` | `article`（旧数据缺省 `image`）。
- 文章字段：`url`、`author`、`published_at`、`excerpt`、`reading_min`、`content_path`、`cover`。
- 目录：`files/cover.jpg`、`files/content.md`、`files/inline/img_01.jpg`。
- 搜索：标题、摘要、正文纯文本、标签；正文单独建 FTS 或并入现有索引。
- 收件箱/归档：与图片共用同一套 status。

## 风险与待验证

1. **登录/付费页**：扩展能拿到渲染后的 DOM，但图片下载可能需要 Cookie。第一版默认不带 Cookie，失败就保留 URL；是否支持「带当前站 Cookie 下载」要单独定（涉及隐私）。
2. **懒加载与虚拟列表**：未滚动到的图片拿不到；批量选择时先自动滚一遍再收集。
3. **视频/GIF/Canvas**：第一版只处理 `<img>`、`srcset`、`background-image`；视频封面按图片处理，视频本体不做。
4. **文章体积**：限制正文 ≤ 2MB、图片 ≤ 30 张、单图 ≤ 20MB，超出截断并提示。
5. **许可**：Defuddle（MIT）、Readability（Apache）、gpui-component（Apache）可用；Karakeep/Linkwarden/SingleFile 是 AGPL，只读思路不抄代码。
6. **扩展商店**：Chrome Web Store 需要开发者账号与审核；内测阶段用「加载已解压的扩展」。
7. **端口发现**：固定端口易冲突；用固定端口段 + 写入 `%APPDATA%/tuxia/bridge.json`（扩展读不到本地文件），改为扩展依次探测 47800–47809，或 app 在窗口标题/剪贴板暴露端口——需实现时定。

## 与现有路线的关系

- 阶段 0（收件箱）不变，先把 status 与收件箱跑通。
- 阶段 1 扩展：图片捕获 + 本地桥 + 文章提取；文章阅读依赖核心库的 `kind` 字段，需先扩核心。
- 阶段 2 解析增强：懒加载、srcset、正文清洗质量、失败兜底。
- 阶段 3 同步、阶段 4 OCR 不变。

## 附：Quiet.md 互通（2026-12-03 追加）

Quiet.md 的笔记是磁盘文件：富文本用 **DocxXML（`.xml`）**，纯文本用 `.md`；图片放在库根的 `.assets/`，
DocxXML 里的路径相对库根（`<img src=".assets/x.png"/>`），Markdown 里相对文件所在目录。

它的复制/粘贴（`src/clipboard.rs`、`src/editor/view.rs`）：

- 复制时同时写 **纯文本 + HTML（CF_HTML / `public.html`）+ 一段 JSON 元数据里的 DocxXML**；
- 粘贴时优先读元数据里的 DocxXML，其次把 HTML 转成 blocks，最后才是纯文本。

对我们的意义：

1. **导出**：生成 DocxXML（`<title>` + `<p>/<h1>/<h2>/<ul>/<ol>/<img>/<callout>`），图片拷到 `.assets/`，
   直接放进 Quiet 库目录即可被识别；也可以同时给 `.md`。
2. **复制粘贴**：最稳的是把 **HTML** 放剪贴板（Quiet 会把 HTML 转 blocks），纯文本放 Markdown 兜底。
   Quiet 自用的 DocxXML 元数据是它 vendored GPUI 的自定义格式，跨应用写不进去，不赌这条路。
3. **验收**：本机装 Quiet，从 tuxia 复制一篇解析好的文章 → 粘贴进 Quiet，标题/段落/列表/图片都在；
   导出的 `.xml` 用 Quiet 打开结构正确。

这部分并入阶段 2（解析与导出），不改变阶段 1 的捕获范围。
