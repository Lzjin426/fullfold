# 契约 v4：浏览器捕获、文章模型与 Quiet 导出（第二批）

> 基线：feat/article-core 从 feat/inbox-core（eacd688）开出并合入 master 文档；
> feat/capture-ext 从 master 开出。两条线并行，主控集成。
> 原则：库仍是文件夹；不引入服务端；扩展只做客户端提取；图片由桌面端下载。

## 1. 本地桥协议（冻结）

- 监听：`127.0.0.1`，端口 `47800–47809` 依次探测，取第一个可用。
- 发现：`GET /v1/health`（无需鉴权）→ `{"app":"tuxia","protocol":1,"library":"lib1","inbox":12}`；无图库时 `library: null`。
- 配对：主控在 app 设置里生成 **6 位配对码**（5 分钟有效、一次性）；扩展 `POST /v1/pair {"code":"123456"}`
  → `200 {"token":"<64 hex>"}` 或 `401 {"error":"bad_code"}`。token 存扩展 `chrome.storage.local`。
- 鉴权：其余请求带 `Authorization: Bearer <token>`；无效 `401`。
- 状态：`GET /v1/status` → `{"library":"lib1","inbox":12,"version":"0.2.0"}`。
- 捕获：`POST /v1/capture`，`Content-Type: application/json`。

### 1.1 捕获载荷

```json
{
  "kind": "images",
  "source": {
    "url": "https://example.com/post",
    "title": "页面标题",
    "site": "example.com",
    "author": null,
    "published_at": null,
    "excerpt": null
  },
  "images": [
    {"url": "https://example.com/a.jpg", "alt": "", "caption": "", "width": 1200, "height": 800, "role": "cover"}
  ]
}
```

文章：

```json
{
  "kind": "article",
  "source": { "...": "同上" },
  "article": {"markdown": "# 标题\n...", "html": "<h1>...</h1>", "text": "纯文本", "reading_min": 6},
  "images": [{"url": "https://example.com/inline.jpg", "role": "inline"}]
}
```

- `images[].role`：`cover` | `inline`；文章正文里的图片 URL 由 app 下载后重写为本地路径。
- 限制：请求体 ≤ 8MB；图片 ≤ 50 张；单图 ≤ 20MB；`markdown` ≤ 1MB；`html` ≤ 4MB。

### 1.2 响应与错误

```json
{"accepted": 3, "duplicates": 1, "failed": [{"url": "https://...", "reason": "http_404"}], "items": ["cap_..."]}
```

- `400` 坏 JSON；`401` 未配对/令牌失效；`409` 没有打开图库；`413` 超限；`422` 不支持的类型；`500` 内部错误。
- 图片下载失败不导致整单失败：保留远程引用，记录进 `failed`，UI 标「未本地化」。

## 2. 核心库（feat/article-core）

### 2.1 数据模型

- `ItemKind { Image, Article }`，默认 `Image`；`Item.kind`。
- 文章复用 `source_url`，新增：`author`、`published_at`（原样字符串）、`excerpt`、`reading_min`、`cover`（相对路径）。
- 新接口：

```rust
pub struct CaptureSource { url, title, site, author, published_at, excerpt }
pub struct CaptureImage { url, alt, caption, width, height, role }
pub struct CaptureArticle { markdown, html, text, reading_min }
pub enum CaptureKind { Images, Article }
pub struct CapturePayload { kind, source, images, article }
pub struct CaptureReport { accepted, duplicates, failed: Vec<(String,String)>, items: Vec<ItemId> }

fn save_capture(&self, payload: &CapturePayload, progress: &mut dyn FnMut(ImportProgress)) -> Result<CaptureReport>;
fn article(&self, id: &ItemId) -> Result<ArticleDoc>; // markdown / html 路径 / 纯文本
fn export_quiet(&self, id: &ItemId) -> Result<QuietExport>; // xml 字符串 + 资源文件清单
```

### 2.2 存储

```
cap_x/
  item.json            kind/status/source_url/author/published_at/excerpt/reading_min/cover
  files/cover.jpg
  files/content.md
  files/snapshot.html  清洗后的整页 HTML（去脚本、去表单、去 iframe）
  files/inline/<sha8>.<ext>
```

- 下载：app 侧 HTTP（超时 15s、重定向 ≤ 3）；按内容 sha256 去重；文件名用哈希前 8 位。
- 清洗：`ammonia` 去 `<script>/<iframe>/<object>/<embed>/<form>` 与事件属性；保留 `style`、`class`、`src`、`href`、`alt`、`title`；
  `img src` 重写为 `files/inline/...` 相对路径。`snapshot.html` 由 app 生成，不信任扩展传来的 HTML。
- 重复：图片按内容哈希；文章按 `规范化 URL + sha256(markdown)`，命中则整单 `duplicates += 1`。
- 搜索：索引新增 `article_text`（清洗后的纯文本，截断 200KB），现有 `Filter.text` 一并命中。
- 状态：文章默认 `inbox`，与图片同一套 inbox/filed/archived。

### 2.3 Quiet 导出

- `export_quiet` 返回 **DocxXML**（`<title>` + `<p>/<h1>/<h2>/<ul>/<ol>/<li>/<blockquote>/<img>/<cite>`）与资源清单。
- 图片路径写成 `.assets/<文件名>`；app 负责把文件复制进 Quiet 库的 `.assets/`。
- 第一版覆盖：标题、段落、标题层级、有序/无序列表、引用、图片、链接、粗斜体、行内代码；表格与代码块下一版。

### 2.4 测试

- 载荷导入（图片/文章）→ item.json 字段、目录结构、cover/inline 落盘。
- 下载失败 → 保留远程 URL 且 `failed` 有记录。
- 清洗：脚本/iframe/事件属性被去掉；`img src` 指向本地。
- 去重：同图两次、同文两次。
- 搜索命中正文；文章默认 inbox；trash/restore 不影响 kind。
- Quiet 导出：XML 可被解析、标题/列表/图片齐全、资源清单存在。
- 旧测试与 inbox 测试全过。

## 3. 浏览器扩展（feat/capture-ext）

- MV3 + TypeScript + Vite；Chrome/Edge；`permissions`: contextMenus, activeTab, scripting, storage；`host_permissions`: `http://127.0.0.1/*`。
- 功能：
  1. 右键图片 →「存入 tuxia」，带页面标题/URL/alt。
  2. 弹窗列出当前页图片（取 `currentSrc`/`srcset` 最大/`data-src`/`background-image`），多选保存；先自动滚一遍触发懒加载。
  3. 「保存整页文章」→ Defuddle 提取（MIT）→ 发送 markdown/html/text/元数据。
  4. 首次使用：输入 6 位配对码；令牌存本地；显示配对状态与图库名。
  5. app 未启动/未配对：明确提示，不静默失败。
- 交付：`extension/` 目录、`README`（加载与调试）、`test/mock-bridge.mjs`（本地假桥）与至少一条自动化测试（提取 + 载荷形状）。
- 不引入 AGPL 代码；Defuddle 以依赖形式使用并保留声明。
- 不做：Firefox/Safari、视频下载、带 Cookie 的受保护图片、云同步。

## 4. 界面（第三批，待核心合入）

- 本地桥服务与设置里的配对码界面。
- 文章卡片（封面 + 标题 + 来源域名 + 阅读时长）与原生阅读页（`TextView::markdown`）。
- 「复制为 Quiet」：剪贴板写 Markdown 纯文本 + HTML；「导出到 Quiet 库」：写 `.xml` + `.assets`。
- 视觉边界：不改现有风格，只在现有结构上加。

## 5. 验收（主控）

1. 扩展配对成功；右键存图 → 收件箱 +1，`item.json` 带 source_url/title。
2. 整页文章 → 收件箱 +1，正文可搜索，离线可读；重复保存被去重。
3. 图片下载失败 → 保留远程 URL 并标注。
4. 不启动 app 时扩展有明确提示。
5. 导出的 `.xml` 在 Quiet 里能打开；从 tuxia 复制文章粘进 Quiet，标题/段落/列表/图片保留。
6. `cargo build --release` 0 error；核心测试全过；扩展测试过。
