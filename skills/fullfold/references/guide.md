# Fullfold 命令行完整指南（供 AI 助手使用）

Fullfold 是本地优先的网页剪藏与图片素材库。`fullfold-cli` 直接读写图库目录，
**不需要启动桌面程序**；桌面程序开着时也能用（同一套文件与索引）。

本文件与 `SKILL.md` 一起构成技能包。运行 `fullfold-cli guide` 会打印本文件。

## 1. 开始前

1. 确认命令存在：`fullfold-cli --version`（Windows 为 `fullfold-cli.exe`）。
2. 确认图库可用：`fullfold-cli status`。
3. 如果提示「命令行工具已在设置中关闭」，请让用户在 **Fullfold → 设置 → Agent**
   中点击「一键安装并配置」（或打开命令行工具）。默认只允许只读检索；
   写命令会返回 `cli_write_disabled`，需用户明确开启「允许 Agent 写入资料库」。
   永不尝试绕过权限或在设置文件里改开关。
4. 图库路径默认取 Fullfold 设置里的当前库（`last`）。多库或用测试库时显式传
   `--library <路径>`，或用环境变量 `FULLFOLD_LIBRARY`。引用文本里给出的
   `fullfold-cli --library ...` 命令应原样执行，避免查错库。

设置文件位置（一般不用手动改）：

- macOS：`~/Library/Application Support/fullfold/settings.json`
- Windows：`%APPDATA%\fullfold\settings.json`
- Linux：`$XDG_CONFIG_HOME/fullfold/settings.json`（回退 `~/.config/fullfold/settings.json`）

旧版目录 `tuxia` 会自动兼容。`FULLFOLD_CONFIG` 可指向另一个设置文件，
`--config <路径>` 优先于它。

## 2. 命令一览

```
fullfold-cli status
fullfold-cli list [关键词…] [选项]
fullfold-cli search <关键词…> [选项]
fullfold-cli read <id> [--max-chars N]
fullfold-cli import <路径…> [--tag T]… [--folder F]… [--note 文字] [--title 标题]
fullfold-cli tag <id…> [--add T]… [--remove T]… [--set T,T] [--clear]
fullfold-cli folder list|create|rename|delete|add|remove …
fullfold-cli archive <id…>
fullfold-cli unarchive <id…>
fullfold-cli file <id…> [--folder F]… [--remove-folder F]… [--status filed|inbox]
fullfold-cli note <id> [文字…] [--clear]
fullfold-cli export-quiet <id> --out <目录> [--format md|xml]
fullfold-cli video-intake <url> [--engines 目录] [--cookie 请求头]
fullfold-cli video-download <id> [--engines 目录] [--cookie 请求头]
fullfold-cli video-engines status|install [--engines 目录]
fullfold-cli guide
```

全局选项：

- `--library <路径>`：图库根目录。
- `--config <路径>`：设置文件。
- `--json`：结构化输出（紧凑 JSON，单行）。
- `--version`、`-h/--help`：版本与帮助，**不受**设置开关限制；
  `guide` 同样不受限制。

## 3. 查询

### status

图库路径、条目总数、未归档 / 收件箱 / 归档 / 回收站、网页剪藏与图片分项、
收藏 / 未读 / 含高亮数量、文件夹（含层级路径与条目数）和标签云。

```sh
fullfold-cli status
fullfold-cli status --json
```

### list / search

```sh
fullfold-cli list --space clips --status inbox --limit 10
fullfold-cli search "本地优先 设计" --space clips --tag 灵感 --json
```

选项：

- `--space clips|gallery|all`：网页剪藏 / 图库 / 全部。
- `--status inbox|filed|archived|trashed`：`filed` 严格表示已整理（不含收件箱）。
- `--folder <id|名称>`：可重复，含子文件夹。
- `--folder-id <fld_…>`：按文件夹 ID 精确筛选（可重复，含子文件夹）；
  不同父目录下的同名文件夹请优先用该参数，避免 `--folder 名称` 查串或报重名。
- `--tag <名称>`：可重复，需同时满足。
- `--color '#RRGGBB'`：按主色筛选，可重复。
- `--favorite`、`--unread`。
- `--sort added-desc|added-asc|title-asc|title-desc|size-desc|size-asc`。
- `--limit`（默认 20，最大 500）、`--offset`。

关键词规则：多个词是 AND；3 个字符以上走全文索引，短词走子串匹配。
搜索范围包括标题、备注、标签、原文件名、来源链接、作者、摘要、
**划词高亮原文与批注**。

JSON：

```json
{"ok":true,"total":12,"offset":0,"limit":20,"count":12,"items":[
  {"id":"cap_…","title":"…","kind":"article",
   "tags":["设计"],"source_url":"https://…","highlight_count":2,
   "added_at":"2026-01-02 03:04","added_at_ms":1760000000000}
]}
```

### read

```sh
fullfold-cli read cap_01j9x2k4m8q0r3s5t7v9w1y3z4
fullfold-cli read cap_… --max-chars 0 --json
```

输出元信息、文件夹路径、全部划词高亮（原文、颜色、批注、偏移、时间）与文章
正文 Markdown。`--max-chars` 默认 20000（按字符），`0` 表示全文。图片条目给出
原图路径，没有正文。

`--json` 的 `body` 为 `{"markdown","truncated","total_chars"}`；正文被截断时
`truncated` 为 true。

## 4. 导入

```sh
fullfold-cli import ~/Downloads/截图.png --folder 灵感
fullfold-cli import ./note.md --tag 阅读清单 --folder 待读 --note "来自周会"
fullfold-cli import ./图片文件夹 --json
```

- 图片：png / jpg / webp / gif / bmp / tiff / ico / svg；目录递归导入。SVG/TIFF/BMP/ICO 会保留原文件并自动生成 PNG 派生图；AVIF/HEIC 暂不支持，请转为 PNG/JPG。
- 文章：`.md`、`.markdown`、`.txt`，整篇进「网页剪藏」空间，正文原样保留。
- 重复图片按 SHA-256 去重；文章按 Markdown 内容与来源 URL 去重。
- 单个文件失败不会中断整批；失败项在输出与 JSON 的 `failed` 里。
- HTML 暂不直接导入，请先转成 Markdown。

### 视频剪藏（手动单条，合规护栏）

```sh
fullfold-cli video-engines install          # 首次安装引擎（yt-dlp + ffmpeg，固定版本 + SHA-256 校验）
fullfold-cli video-intake <url>             # 秒存：只存封面与元数据，不触发下载
fullfold-cli video-download <id>            # 手动下载并原地升级为可离线播放
```

- `video-engines install` 会下载并写入本机引擎文件，属于写操作；关闭写入权限时会被拒绝，`video-engines status` 仍只读。
- 支持普通网页、X、微博、小红书；视频剪藏进入「网页剪藏」空间，不进图库。
- 下载只能由用户手动、单条触发：不批量、不追更；检测到 DRM / 会员内容会明确拒绝。
- 下载用临时文件 + 原子改名落盘；失败保留卡片，可重试；`--cookie` 只传给本次
  探测 / 下载，不落盘。
- 抓取的视频仅供个人离线归档，不得再分发。

## 5. 整理

```sh
fullfold-cli tag cap_… --add 灵感 --add 设计
fullfold-cli tag cap_… --remove 灵感
fullfold-cli tag cap_… --set 设计,已读
fullfold-cli tag cap_… --clear

fullfold-cli folder list
fullfold-cli folder create 选题 --space clips
fullfold-cli folder create 2026 --parent 选题
fullfold-cli folder rename 选题 2026-选题
fullfold-cli folder add 选题 cap_…
fullfold-cli folder remove 选题 cap_…
fullfold-cli folder delete 2026-选题

fullfold-cli file cap_… --folder 选题
fullfold-cli file cap_… --status inbox
fullfold-cli archive cap_…
fullfold-cli unarchive cap_…
fullfold-cli note cap_… "周四前读完"
fullfold-cli note cap_… --clear
```

- 文件夹参数可用 ID 或名称；名称不唯一时必须用 ID。
- `folder delete` 只删文件夹，不删条目。
- `archive` / `file` / `tag` 都是可逆操作；**没有**删除命令：回收站需要用户
  在桌面程序里确认，CLI 不代劳。
- 标签统一小写去重，与桌面程序一致。

## 6. 导出到 Quiet

```sh
fullfold-cli export-quiet cap_… --out ./导出
fullfold-cli export-quiet cap_… --out ./导出 --format xml
```

- `md`（默认）：Quiet 可导入的 Markdown，含来源、备注、划词高亮与批注；
  图片复制到同目录并改成相对文件名。
- `xml`：DocxXML 富文本文档，图片放 `<目录>/.assets/`。
- 不覆盖已有文件，重名自动加 `-2`、`-3`。
- 开发版构建另有 `dev-samples`（播种 / 重置样例）：`--status` 只读，缺省 `--seed` 与 `--reset` 写库并同样受写入权限闸门约束。

## 7. 输出与退出码

- 默认输出中文文本；`--json` 输出单行紧凑 JSON，顶层 `"ok": true`。
- 错误写 **stderr**；`--json` 时错误也是 JSON：
  `{"ok":false,"error":{"code":"cli_disabled","message":"…"}}`。
- 退出码：

| 码 | 含义 |
| --- | --- |
| 0 | 成功 |
| 1 | 运行错误（IO、索引、锁） |
| 2 | 用法错误 |
| 3 | 图库不可用或未配置 |
| 4 | 找不到条目 / 文件夹 |
| 5 | 命令行已在设置中关闭 |
| 6 | 不支持（格式、能力） |

建议脚本判断：`0` 成功；`4` 说明 ID 不存在；`5` 让用户去设置里打开；
`3` 让用户确认图库路径。不要凭错误文本解析。

## 8. 安全边界

- 只通过 `fullfold-cli` 读写图库，**不要**直接改 `item.json`、`.fullfold/`
  下的索引或文件；桌面程序会用索引覆盖你的改动。
- CLI 不会删除条目、不会清空回收站、不会修改用户设置。需要这些操作时请让用户
  在桌面程序里做。
- 划词高亮与批注目前只读；不要试图通过 `read` 的偏移去猜测写入格式。
- 用户图库是正式数据。批量打标签 / 归档前先 `list` 或 `search` 确认范围；
  一次只改一小批，并保留命令输出里的 ID，方便回退（`unarchive`、`tag --remove`、
  `folder remove`）。
- 不要为了测试往用户正式库里 `import`。测试请用 `--library` 指向临时图库。

## 9. 排障

| 现象 | 处理 |
| --- | --- |
| 退出码 5 | 用户在 Fullfold 设置里打开「命令行工具」 |
| 退出码 3 / 没有可用图库 | 用 `--library` 指定，或让用户在桌面程序里打开图库 |
| `库被占用` | 桌面程序正在写入；稍后重试，不要杀进程 |
| `数据损坏` | 让用户在桌面程序里重建索引（删除 `.fullfold/index.db` 后重启），不要手改 JSON |
| 中文乱码（Windows） | 在 PowerShell 7 / Windows Terminal 里运行；或加 `--json` |

## 10. 版本与更新

技能目录里的 `version.json` 是版本元数据。检查更新：

```sh
python skills/fullfold/scripts/check_update.py
```

脚本会：

1. 从自身位置反查技能目录与版本，不猜路径；
2. 检测技能目录或其父目录是否是软链接 / 目录联接：是则指出真实源目录，
   提醒去源目录更新，**绝不覆盖链接本身**；
3. 比对 `Lzjin426/fullfold` 仓库的最新技能版本（默认 24 小时最多请求一次，
   `--force` 强制检查）；
4. 离线或超时静默降级，退出码 0，不阻断 AI 主任务。

常用参数：`--force`、`--json`、`--mock-remote-version 9.9.9`、
`--remote-file <本地 version.json>`、`--timeout 5`。
