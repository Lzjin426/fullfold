# Fullfold 意见反馈 Worker

一个部署在 Cloudflare 免费套餐上的薄中转 Worker（**只用 Worker + R2，不用 D1、不接飞书**），
把客户端提交的意见写入一个**私有 GitHub 反馈仓库**的 Issue，并让客户端按 Issue 编号查询状态与官方回复。

| 路由 | 方法 | 作用 |
|---|---|---|
| `/v1/feedback` | `POST` | 接收 multipart 表单：反馈类型、问题描述、最多 3 张截图、可选诊断信息；截图写入 R2，Issue 建在私有反馈仓库 |
| `/v1/feedback/:number` | `GET` | 读取 Issue 标题 / 标签状态 / 受控截图 / 仅带「回复：」前缀的官方回复 |
| `/v1/feedback/images/:key` | `GET` | 从 R2 读取截图字节（App 的「我的反馈」经 Worker 取图；Issue 正文也可用 R2 自有子域直链） |

## 契约要点

- 状态标签（GitHub Issue labels）：`已收到` / `排查中` / `已修复` / `暂不计划`；新建 Issue 默认打 `已收到`。
  多条状态标签同时存在时按 `已修复` → `暂不计划` → `排查中` → `已收到` 取第一条。
- 官方回复：只有评论正文（去掉前导空白后）以 `回复：` 或 `回复:` 开头的评论会同步；
  返回时剥掉前缀；其它内部排查评论不返回。
- 截图：最多 3 张，单张 ≤ 5 MiB；服务端按真实文件头识别 PNG / JPEG / WebP / GIF，不信任客户端 MIME/文件名；
  R2 key 为随机 UUID + 规范扩展名；客户端原始文件名与本地路径不会写入 Issue。
- 诊断信息：`app_version`、`os_version`、`diagnostics`（脱敏日志）均可缺省；客户端取消勾选诊断信息时不发送这些字段。
- 基础限流：同一客户端（仅使用 `CF-Connecting-IP` 的单向指纹，不保存原始 IP）每 10 分钟最多提交 5 次，
  读接口每 60 秒 120 次；超限返回 `429` 与 `Retry-After`。
- 隐私：Worker 不写 `console` 日志，不持久化 IP，不提供任意代理；所有错误只返回固定错误码。

## 错误码

| HTTP | `error` | 含义 |
|---|---|---|
| 400 | `empty_description` / `description_too_long` / `invalid_kind` / `too_many_screenshots` / `screenshot_too_large` / `invalid_screenshot` / `invalid_screenshot_type` / `unknown_field:*` 等 | 表单校验失败 |
| 404 | `not_found` / `invalid_issue_number` / `invalid_image_key` | 编号或图片 key 无效 / 不存在 |
| 413 | `payload_too_large` | 请求体超限 |
| 429 | `rate_limited` | 触发限流 |
| 502 | `github_error` / `screenshot_storage_error` | 上游 GitHub 或 R2 失败 |
| 503 | `service_not_configured` / `screenshot_storage_not_configured` | 尚未配置仓库/令牌或 R2 绑定 |

## 本地自动化测试（不联网）

```bash
cd services/feedback-worker
npm test
```

测试使用 Node 24 内置 `node:test` 与真实 `Request` / `FormData`，注入 Fake R2 与 Fake GitHub，
覆盖创建反馈、截图上传与失败回滚、全部校验/超限拦截、状态标签映射、官方回复过滤、图片代理、
缺失凭据、限流与原始 IP 不入桶、方法/路径路由。无需安装任何 npm 依赖。

## 部署步骤（需主控在拿到凭据后手动执行）

1. 新建一个**私有** GitHub 仓库作为反馈载体，在仓库 Labels 中创建四个状态标签：
   `已收到`、`排查中`、`已修复`、`暂不计划`。
2. 创建 GitHub **fine-grained personal access token**：Repository access 仅选该私有反馈仓库；
   Permissions 仅授予 **Issues: Read and write**（Metadata: Read-only 随附），其余全部 No access。
3. 创建 R2 桶 `fullfold-feedback-screenshots`（或自定义桶名并同步修改 `wrangler.toml`），
   并在 R2 设置里绑定一个**自有子域**用于公开显示 Issue 正文里的截图。
4. 编辑 `wrangler.toml`：
   - `vars.GITHUB_FEEDBACK_REPO = "owner/repo"` 替换为真实私有反馈仓库；
   - `vars.R2_PUBLIC_BASE = "https://<R2 自有子域>"` 替换为真实子域地址；
   - 取消 `routes` 注释并替换为 Worker 的自有子域（如 `feedback-api.example.com`，不要用 `workers.dev`）。
5. 写入密钥（只存在 Cloudflare Secret，绝不写进仓库/`wrangler.toml`）：
   ```bash
   cd services/feedback-worker
   npx wrangler secret put GITHUB_TOKEN
   npx wrangler deploy
   ```
6. 客户端侧配置 Worker 地址（正式构建可由发布环境注入，或运行时环境变量）：
   `FULLFOLD_FEEDBACK_ENDPOINT=https://<Worker 自有子域>`。
   客户端只读取该地址，不包含任何 GitHub 令牌或 R2 凭据。

## 需要的部署凭据（待提供）

- 私有反馈仓库的 `owner/repo` 全名；
- 仅限该仓库 **Issues: Read and write** 的 GitHub fine-grained PAT；
- Cloudflare 账号下用于 R2 截图公开访问的自有子域，以及 Worker 自身使用的自有子域。
