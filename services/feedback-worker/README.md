# Fullfold 意见反馈 Worker

一个部署在 Cloudflare 免费套餐上的薄中转 Worker（**只用 Worker + R2，不用 D1、不接飞书**），
把客户端提交的意见写入一个**私有 GitHub 反馈仓库**的 Issue，并让客户端按 Issue 编号查询状态与官方回复。

| 路由 | 方法 | 作用 |
|---|---|---|
| `/v1/feedback` | `POST` | 接收 multipart 表单：反馈类型、问题描述、最多 3 张截图、可选的软件版本与系统版本；截图写入 R2，Issue 建在私有反馈仓库；响应含不可猜测的追踪 `token` |
| `/v1/feedback/:number` | `GET` | 校验请求头 `X-Feedback-Token` 后读取 Issue 标题 / 标签状态 / 受控截图路径 / 官方回复（仓主与非 bot 维护者评论；旧「回复：」前缀兼容剥离）；缺失或错误 token 一律 404 |
| `/v1/feedback/images/:key` | `GET` | 从 R2 读取截图字节：App 携带 `n=<编号>` + `X-Feedback-Token` 且核验 key 属于该 Issue；Issue 正文使用单图签名 `?sig=` capability |

## 契约要点

- 状态标签（GitHub Issue labels）：`已收到` / `排查中` / `已修复` / `暂不计划`；新建 Issue 默认打 `已收到`。
  多条状态标签同时存在时按 `已修复` → `暂不计划` → `排查中` → `已收到` 取第一条。
- 官方回复：仓主（`author_association` 为 `OWNER`）或非 bot 维护者（`MEMBER` / `COLLABORATOR` 且 `user.type != "Bot"`）的评论默认同步；
  普通用户、未知身份、bot 与空评论忽略。正文（`trim` 后）以 `[内部]`、`内部：` 或 `内部:` 开头的内部备忘完全隐藏（即使带回复前缀）；
  旧 `回复：` / `回复:` 前缀继续兼容，展示时只剥离开头一个前缀并保留其余正文与换行。
- 截图：最多 3 张，单张 ≤ 5 MiB；服务端按真实文件头识别 PNG / JPEG / WebP / GIF，不信任客户端 MIME/文件名；
  R2 key 为随机 UUID + 规范扩展名；客户端原始文件名与本地路径不会写入 Issue。
- 基础信息：`app_version`、`os_version` 均可缺省（缺省时对应行不写入 Issue）；客户端提交时自动附带两项，不读取本地日志。
  旧客户端可能发送的 `diagnostics` 字段会被安全接受并忽略，不返回 400，也绝不写入 Issue 正文；新建 Issue 只含反馈类型、问题描述、软件版本、系统版本与截图。
- 追踪凭据：连续递增 Issue 编号不是凭据。创建成功时服务端用 `FEEDBACK_TOKEN_SECRET` 对编号做
  HMAC-SHA256（截断 128-bit）并返回 `token`；客户端本地保存 `{number, token}`，查询状态与取图都需携带它。
  缺失/错误 token 与不存在的编号统一返回 `404 not_found`，且不会触达 GitHub，避免枚举编号存在性。
- 图片鉴权与归属：R2 桶保持私有、不配置公开子域直链。Issue 正文里的截图链接是绑定单个 R2 key 的
  HMAC 签名 URL（`?sig=`）；客户端取图走 `/v1/feedback/images/:key?n=<number>` + `X-Feedback-Token`，
  服务端还会核对该 key 确实出现在该 Issue 正文的受控截图段中。匿名或跨 Issue 取图一律 404。
- 输入防注入：用户描述中的 HTML 注释标记与 @ 提示会被中和，避免伪造 Worker 受控截图段或提及注入。
- 请求体上限：声明 `Content-Length` 超限直接 `413`；无 `Content-Length` / chunked 请求在解析 multipart 前
  流式读取并硬性截断到 16 MiB（小于平台层限额，平台层流量清洗仍由 Cloudflare 提供）。
- 基础限流：同一客户端（仅使用 `CF-Connecting-IP` 的单向指纹，不保存原始 IP）每 10 分钟最多提交 5 次，
  读接口每 60 秒 120 次；超限返回 `429` 与 `Retry-After`。
- 隐私：Worker 不写 `console` 日志，不持久化 IP，不提供任意代理；所有错误只返回固定错误码。

## 错误码

| HTTP | `error` | 含义 |
|---|---|---|
| 400 | `empty_description` / `description_too_long` / `invalid_kind` / `too_many_screenshots` / `screenshot_too_large` / `invalid_screenshot` / `invalid_screenshot_type` / `unknown_field:*` 等 | 表单校验失败 |
| 404 | `not_found` / `invalid_image_key` | 凭据缺失/错误、编号或图片 key 不存在/不属于该 Issue（不泄露存在性） |
| 413 | `payload_too_large` | 请求体超限（含无 Content-Length 的流式读取硬上限） |
| 429 | `rate_limited` | 触发限流 |
| 502 | `github_error` / `screenshot_storage_error` | 上游 GitHub 或 R2 失败 |
| 503 | `service_not_configured` / `screenshot_storage_not_configured` | 尚未配置仓库/令牌/`FEEDBACK_TOKEN_SECRET` 或 R2 绑定 |

## 本地自动化测试（不联网）

```bash
cd services/feedback-worker
npm test
```

测试使用 Node 24 内置 `node:test` 与真实 `Request` / `FormData`，注入 Fake R2 与 Fake GitHub，
覆盖创建反馈与 token 回执、截图上传与失败回滚、旧 `diagnostics` 字段被忽略且正文无日志、全部校验/超限拦截（含无 Content-Length 流式截断）、
状态标签映射、官方回复过滤、编号枚举与错误 token 拒绝、图片签名/归属鉴权、描述标记与提及中和、
缺失凭据、限流与原始 IP 不入桶、方法/路径路由。无需安装任何 npm 依赖。

## 部署步骤（需主控在拿到凭据后手动执行）

1. 新建一个**私有** GitHub 仓库作为反馈载体，在仓库 Labels 中创建四个状态标签：
   `已收到`、`排查中`、`已修复`、`暂不计划`。
2. 创建 GitHub **fine-grained personal access token**：Repository access 仅选该私有反馈仓库；
   Permissions 仅授予 **Issues: Read and write**（Metadata: Read-only 随附），其余全部 No access。
3. 创建 R2 桶 `fullfold-feedback-screenshots`（或自定义桶名并同步修改 `wrangler.toml`）；
   桶保持**私有**，不要开启公开子域/直链，截图只经 Worker 鉴权端点读取。
4. 编辑 `wrangler.toml`：
   - `vars.GITHUB_FEEDBACK_REPO = "owner/repo"` 替换为真实私有反馈仓库；
   - 取消 `routes` 注释并替换为 Worker 的自有子域（如 `feedback-api.example.com`，不要用 `workers.dev`）。
5. 写入密钥（只存在 Cloudflare Secret，绝不写进仓库/`wrangler.toml`；示例值为占位符）：
   ```bash
   cd services/feedback-worker
   npx wrangler secret put GITHUB_TOKEN
   # 生成至少 32 字节随机值（例如 openssl rand -hex 32），不要复用其它服务的密钥
   npx wrangler secret put FEEDBACK_TOKEN_SECRET
   npx wrangler deploy
   ```
6. 客户端侧配置 Worker 地址（正式构建可由发布环境注入，或运行时环境变量）：
   `FULLFOLD_FEEDBACK_ENDPOINT=https://<Worker 自有子域>`。
   客户端只读取该地址，不包含任何 GitHub 令牌或 R2 凭据。

## 需要的部署凭据（待提供）

- 私有反馈仓库的 `owner/repo` 全名；
- 仅限该仓库 **Issues: Read and write** 的 GitHub fine-grained PAT；
- `FEEDBACK_TOKEN_SECRET`（≥ 32 字节随机占位值，由部署者用 `wrangler secret put` 写入）；
- Cloudflare 账号下 Worker 自身使用的自有子域（R2 桶保持私有，无需公开子域）。
