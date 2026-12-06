# 契约 v7：保存整页时把页面视频存进文章

> 目标：「保存整页」（弹窗按钮、右键菜单、快捷键）发现页面里有视频时，默认把视频一并存进这篇文章的条目目录，
> 并在正文中视频原来的位置嵌入指向本地文件的链接。只做本地存储。
> 不做：HLS（`.m3u8`）、无法配对到真实地址的 `blob:`、桌面端按 URL 兜底下载、扩展侧开关选项。

v6 的 `POST /v1/capture/video` 保持不变；v7 只在 `X-Fullfold-Meta` 里增加三个可选字段，并新增一个错误码。

## 1. 协议版本

- `GET /v1/health` 的 `protocol` 从 `2` 升到 `3`。
- 扩展只在 `protocol >= 3` 时为文章插入视频占位、上传附带视频；否则按 v6 以前的方式只保存文章（不插占位、不发视频）。
- 其他端点字段与行为不变；单独保存视频（视频面板、右键「保存视频」）仍只要求 `protocol >= 2`。

## 2. 扩展侧流程

1. 探测 `/v1/health`；`protocol >= 3` 时提取正文前把正文里的每个 `<video>` 换成占位。
   占位在提交的 `article.markdown` 中独占一行：

   ```markdown
   [▶ 视频](<原页面 URL>)
   ```

   链接文字固定为 `▶ 视频`，地址为原页面 URL（含空白或括号时用 `<...>` 包裹）。
   `article.html` 中对应位置为 `<a href="原页面URL">▶ 视频</a>`。
2. `POST /v1/capture` 保存文章；文章 ID 取响应的 `items[0]`。
   - 去重命中（`items` 为空、`duplicates > 0`）：不上传任何视频，提示「文章已存在」。
   - 进入离线队列或失败：不上传视频。
3. 对每个可保存的视频：浏览器内下载（offscreen 文档），再 `POST /v1/capture/video`，meta 带 `attach_to` / `slot` / `name`。
4. 视频与占位的配对：
   - 占位对应的 `<video>` 有直链：精确对应该占位；
   - `blob:` 或取不到地址的 `<video>`：按 DOM 顺序依次配对嗅探/扫描到的、尚未被占用的地址；
   - 没有对应占位的其余可保存地址：不带 `slot`，追加到文末。
5. `.m3u8`、配不上的 `blob:`、下载或上传失败：跳过该视频，文章照常保存；写诊断日志，并提示「N 个视频未保存」。

## 3. `X-Fullfold-Meta` 新增字段

```json
{
  "page_url": "https://example.com/post/1",
  "page_title": "文章标题",
  "video_url": "https://cdn.example.com/a.mp4",
  "attach_to": "cap_20261206_abcd",
  "slot": 0,
  "name": "a.mp4"
}
```

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `attach_to` | string，可缺省 | 要附加进的文章条目 ID。非空、≤128 字符、只含 `[A-Za-z0-9_-]`，否则 `400 bad_meta` |
| `slot` | 非负整数，可缺省 | 替换文章中第几个视频位置（从 0 起）。只在有 `attach_to` 时允许，否则 `400 bad_meta`；类型不对同样 `400 bad_meta` |
| `name` | string，可缺省 | 正文链接里显示的文件名；桌面端会再清洗（见 4.2） |

不带 `attach_to` 时行为与 v6 完全相同（新建 `kind=video` 条目）；带 `attach_to` 时 `tags` / `folders` / `note` 被忽略。

## 4. 落库（核心库 `attach_video_to_article`）

### 4.1 存储位置

- 视频文件：`<文章目录>/files/video/<sha256 前 8 位>.<ext>`。
- `ext` 取 `name` 的扩展名（须为已知视频扩展名），否则为 `mp4`。
- 落盘前在 staging 目录探测，确认是视频；探测失败返回 `not_video`，文章不变。
- 在库写锁内用原子写入更新 `content.md` 与 `snapshot.html`，并刷新索引文本（正文搜索能搜到视频名）。

### 4.2 正文写法

`content.md` 中每个视频独占一行：

```markdown
[▶ 原文件名.mp4](files/video/<sha8>.mp4)
```

`name` 清洗：去掉 `/ \ [ ] ( ) < >` 与反引号，空白/控制字符折成一个空格，最长 200 字符，为空时用「视频」。

### 4.3 slot 计数与替换规则

- slot 从 0 起，按 Markdown 中出现顺序数「独占一行」的视频位置：
  链接文字为 `▶ 视频` 且地址等于文章 `source_url`（规范化后比较）的占位行，加上已经替换过的 `[▶ …](files/video/…)` 行。
  代码块里的行不计数。
- 所以先附加 slot 1、再附加 slot 0，两个视频都能落在各自原来的位置。
- `slot` 指向的是占位：替换该行（保留缩进）。
- `slot` 缺省、越界或指向的已是视频：追加到正文末尾（`\n\n` + 链接行）。
- `snapshot.html`：对应位置的 `<a href="原页面URL">▶ 视频</a>` 换成 `<a href="files/video/…">▶ name</a>`；找不到时在末尾追加 `<p>…</p>`。

### 4.4 重复

同一文章里已有同一文件（同 sha8 + ext）且正文已链接、而本次 `slot` 也不是指向占位时，不重写任何文件，
报告 `{"accepted": 0, "duplicates": 1, ...}`。

## 5. 响应

成功 `200`：`{"accepted": 1, "duplicates": 0, "failed": [], "items": ["<文章 ID>"]}`。

在 v6 错误表基础上新增：

| 状态 | `error` | 含义 |
| --- | --- | --- |
| 404 | `article_not_found` | `attach_to` 指向的条目不存在，或不是文章 |

## 6. 桌面端阅读

阅读页点击指向 `files/video/` 的相对链接时，用系统默认播放器打开条目目录下的对应文件；
带 `..`、空段或反斜杠的地址不处理。

## 7. 日志

- 桥：`BRIDGE video capture rejected: article not found (...)`。
- app：`VIDEO ATTACH failed: ...`。
- 扩展诊断日志新增事件：`article_video.skipped`（跳过原因 `hls` / `blob_unmatched`）、
  `article_video.failed`（发现或派发失败）、`article_video.dispatched`。
