# 契约 v6：浏览器扩展抓取网页视频

> 目标：扩展在页面里找到视频地址（如知乎 `vdn3.vzuu.com/...mp4`），由浏览器带登录态与 Referer 下载，
> 再把原始字节一次性上传给桌面端，落库为 `kind=video` 的收件箱条目。
> 不做：桌面端按 URL 兜底下载、分块/断点续传、HLS（`.m3u8`）、`blob:`、站点专项接口解析。

## 1. 协议版本

- `GET /v1/health` 的 `protocol` 从 `1` 升到 `2`。
- 扩展只在 `protocol >= 2` 时发起视频上传；否则提示升级桌面端，不发请求。
- 其他端点（`/v1/pair`、`/v1/status`、`/v1/check`、`/v1/capture`）字段与行为不变，`/v1/capture` 仍是 64MB 上限。
  扩展判断桥是否可用时应接受 `protocol >= 1`。

## 2. `POST /v1/capture/video`

### 2.1 请求

| 项 | 要求 |
| --- | --- |
| `Authorization` | `Bearer <token>`，必填 |
| `Content-Type` | 视频 MIME，如 `video/mp4`、`video/quicktime`；用于推断扩展名 |
| `Content-Length` | 必填且大于 0；上限 1GB（`1073741824` 字节） |
| `Transfer-Encoding` | 不支持，出现即 400 |
| `X-Fullfold-Meta` | 必填：UTF-8 JSON 的标准 Base64 编码（见 2.2） |
| body | 视频原始字节（不做 Base64），整段一次上传 |

CORS：`Access-Control-Allow-Headers` 含 `X-Fullfold-Meta`。

### 2.2 `X-Fullfold-Meta`

解码后必须是 JSON 对象，字段均可缺省：

```json
{
  "page_url": "https://www.zhihu.com/question/1/answer/2",
  "page_title": "页面标题",
  "video_url": "https://vdn3.vzuu.com/HD/xxxx.mp4?auth_key=...",
  "tags": ["视频"],
  "folders": ["<folder id>"],
  "note": "备注"
}
```

### 2.3 处理顺序

桥读完请求行与 header 就路由，按以下顺序校验，任一失败即返回，**此时不落盘；回复后最多丢弃 16MB / 1 秒未读 body 以便客户端读到状态码**：

1. 鉴权 → `401 bad_token`
2. `Content-Length` 缺失、非法或为 0 → `400 missing_content_length`
3. 超过 1GB → `413 too_large`
4. `X-Fullfold-Meta` 缺失或非法 → `400 bad_meta`
5. 没有打开的库（或 app 未配置视频临时目录）→ `409 no_library`

校验通过后，body 分块流式写入库 staging 目录（`<元数据目录>/staging/upload-*.part`，与条目目录同卷，可直接 rename）。
上传中断（连接关闭、超时、字节数不足）时删除临时文件并尽量返回 `400 incomplete_body`。

写完后经 channel 把「元数据 + 临时文件路径」交给 app，同步等待结果（与 `/v1/capture` 同为 90 秒）。

### 2.4 落库（核心库 `save_captured_video`）

- 流式计算 SHA-256，按哈希查重；重复时删除临时文件，报告 `duplicates: 1`。
- 原件移入 `staging/<id>/files/original.<ext>`：扩展名优先按 `Content-Type`
  （`video/mp4`→`mp4`、`video/quicktime`→`mov`、`video/x-m4v`→`m4v`），其次按视频 URL 后缀，都不认识时为 `mp4`。
- 与本地视频导入共用后续步骤：探测时长/尺寸、写 `poster.jpg`、色板、`item.json`、移入条目目录、写索引。
- `source_url` = `page_url`；标题 = `page_title`，为空时用视频 URL 的文件名（去扩展名）；`status = inbox`；
  `tags` 规范化去重，`folders` 忽略不存在的 ID，`note` 去首尾空白（与 `/v1/capture` 一致）。
- 探测失败（不是视频，例如下载到错误页）→ 清理临时文件与 staging，不新增索引行。
- 仅 macOS 支持；其他平台返回「不支持」。

### 2.5 响应

成功 `200`，结构与 `/v1/capture` 相同：

```json
{"accepted": 1, "duplicates": 0, "failed": [], "items": ["cap_..."]}
```

错误体均为 `{"error": "<code>", "detail"?: "<说明>"}`：

| 状态 | `error` | 含义 |
| --- | --- | --- |
| 400 | `missing_content_length` | 缺少或为 0 的 `Content-Length` |
| 400 | `bad_meta` | `X-Fullfold-Meta` 缺失或非法 |
| 400 | `incomplete_body` | 上传中断 |
| 400 | `bad_request` | 请求格式错误（含 `Transfer-Encoding`） |
| 401 | `bad_token` | 未配对或 token 失效 |
| 409 | `no_library` | 桌面端没有打开库 |
| 413 | `too_large` | 超过 1GB |
| 422 | `not_video` | 内容不是可识别的视频 |
| 422 | `unsupported_platform` | 当前平台不支持视频（非 macOS） |
| 500 | `internal` | 其他失败（含等待 app 超时） |

## 3. 日志

桥与 app 没有统一日志设施，视频上传的关键节点（开始与字节数、鉴权失败、超限、中断、落库结果/失败原因）
以 `BRIDGE video ...` / `VIDEO CAPTURE ...` 前缀写到标准错误，URL 截断到 120 字符。
