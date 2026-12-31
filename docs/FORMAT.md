# Fullfold 本地磁盘格式真相源

> 与代码冲突时以 `crates/core/src/` 为准（`model.rs`、`util.rs`、`index.rs`、`library_txn.rs`、`staging.rs`、`external_tags.rs`、`video/`、`live_photo.rs`）。本文只记稳定契约与不变量，不抄易腐行号。

## 1. 数据真相源与派生层

- **真相源**：图库根目录下的条目目录 `YYYY/YYYY-MM/<cap_…>/item.json` 与 `files/` 原始文件；`library.json` 保存文件夹树与空间标签；`external-tags.json` 保存外部文件夹图片标签。
- **可删重建派生层**：`.fullfold/index.db`（SQLite + FTS5）及其 `index.db-*` 派生文件（含统一图库锁 `index.db-library.lock`，不进真相源快照）、`.fullfold/cache/**`（缩略图、Apple 预览、视频封面/临时缓存、视频下载租约工作区 `video-downloads/`、外部搜索索引）。删除后下次打开自动重建，不丢用户数据。
- **原子写盘**：所有 JSON/文本真相源经同目录临时文件 `.<name>.<ulid>.tmp` → `write_all` → `fsync` → 原子改名（Unix 追加父目录 fsync）；不允许原地覆盖。
- **未知字段保留**：`item.json`、`library.json` 与 `folders[]` 记录均用 `extra`（serde flatten）保留未知同级字段并在写回时原样写回；旧版本程序不会误删新版本字段。

## 2. 图库根目录结构

```text
<library-root>/
  YYYY/YYYY-MM/<cap_…>/                 # 条目目录（UTC added_at 决定年月；目录名必须等于 item.id）
    item.json                           # 条目元数据（真相源）
    files/                              # 原件、派生文件与临时哨兵（内容文件仅通过 item.json 相对路径引用）
      original.<ext>                    # 图片/视频本地原件；ext 为小写扩展名
      render.png                        # SVG/TIFF/BMP/ICO 的派生显示图（原始件仍保留）
      live.<ext>                        # 实况照片伴生短视频（≤ 24 MiB，is_live_photo=true）
      content.md / snapshot.html        # 文章正文与清洗后的离线网页快照（无可信 HTML 时无快照）
      inline/<sha8>.<ext>               # 文章正文配图（按内容 SHA-256 前 8 位命名；普通 PNG 封面共用）
      cover.<ext> / cover.png           # 非 PNG 或派生格式封面原件/预览（旧布局兼容）
      poster.<ext>                      # 视频秒存封面（历史单槽；新视频专属封面为 files/videos/<vid>.<ext>）
      videos/<vid>.jpg|png|webp、videos/<vid>.mp4   # 视频专属封面与下载后的播放文件
      .download.lock                    # 下载中 token 哨兵（仅 token 文本，无常驻打开句柄；空闲时不存在）
      site-icon.png / avatar.png        # 可选站点图标与作者头像
      quote-avatar-<序号>.png           # 可选 X 引用作者头像
    versions/<13位毫秒时间戳>-<rev>.md    # 文章 Quiet 版本快照（可选）
  .fullfold/                            # 元数据目录（旧库存在 .tuxia/ 且无 .fullfold/ 时沿用 .tuxia/）
    library.json                        # 库身份、revision、文件夹树、空间标签、待清理文件夹
    index.db (+ -wal / -shm)            # 派生 SQLite/FTS5 索引，可删
    index.db-library.lock               # 统一图库锁（条目/元数据/索引维护共用；位于 index.db-* 派生前缀，只读打开不创建）
    library.lock                        # 旧版图库锁：仅当已有该文件时兼容获取，新代码不创建
    external-tags.json                  # 外部文件夹图片标签（可选，无则视为空表）
    cache/                              # 全部可删：thumbs/、apple-photos/、video-thumbs/、external-search.db、video-downloads/
      video-downloads/<条目ID>/<token>/owner.lock  # 视频下载工作目录 + OS 独占锁存活租约（活跃受保护，进程退出释放）
    trash/<cap_…>/                      # 回收站条目（保留 item.json 与 files/，item.deleted_at 非空）
    staging/                            # 新条目暂存：<id>/item/（载荷）+ <id>/owner.lock（租约）
    staging.lock                        # 暂存创建/发布/回收互斥锁
    dev-samples.json                    # 仅开发版样例清单，非必需
```

- 旧版暂存目录 `<meta>/tmp/` 仅按第 6 节保守回收；新代码只写 `staging/`（`tmp` 在 iCloud Drive 会被排除同步）。
- 回收站条目在 `<meta>/trash/<id>/`：移入回收站时从规范目录移动过去并写 `deleted_at`；恢复移动回规范目录并清空 `deleted_at`；永久清空只删除 `trash/` 下对应目录与索引行。

## 3. `item.json`

- 当前版本常量：`ITEM_SCHEMA_VERSION = 1`（图片/文章写入）、`VIDEO_ITEM_SCHEMA_VERSION = 2`（视频剪藏写入）、`MAX_ITEM_SCHEMA_VERSION = 2`。缺失 `schema_version` 按 1 读取；单条 `> 2` 返回 `CoreError::Unsupported` 并拒绝打开/重建索引，绝不降级误读；普通损坏或暂不可读条目按第 5、8 节跳过并保留重试。
- **必填字段**：`id`（`cap_` + 26 位 ULID 风格小写串）、`title`、`added_at`（RFC3339，目录路径由它推导）、`original_filename`、`ext`、`bytes`、`width`、`height`、`sha256`。
- **常用字段与默认值**（缺省均兼容旧库零迁移）：
  - 组织：`kind`（`image`｜`article`｜`video`，非法/缺失按 `image`）、`status`（`inbox`｜`filed`｜`archived`，缺失按 `filed`）、`note`、`tags`（小写去重排序）、`folders`（`FolderId` 数组，自动去重）、`favorite`、`read`、`read_progress`（0.0–1.0）、`deleted_at`（RFC3339 或 null）、`updated_at`（RFC3339 UTC，最近一次用户可见写入时间，旧条目缺省）、`rev`（`u64`，每次用户可见写入 `+1`，缺省 0 不落盘）。所有用户可见写入（含 `Patch`、批量导入、文件夹/标签/评分/标注保存）统一经 `write_item_json` 的 touch 入口更新 `updated_at`/`rev`。
  - 媒体：`palette`（最多 8 个 `#RRGGBB`）、`palette_version`（0=旧算法，后台回填当前版本）、`source_path`、`source_url`、`source_open_url`（仅本机私有、仅用于“打开来源”，保存少数站点打开所需的最小私有参数；公开来源/快照/导出/索引/复制/展示仍只用清洗后的 `source_url`，导出时剔除）、`author`、`published_at`、`excerpt`、`reading_min`、`duration_ms`、`expected_bytes`、`platform`、`media_url`、`video_file`、`videos[]`、`cover`、`cover_derived`（true 表示 `cover` 是视频 poster 的内容寻址派生文件 `files/cover-<sha256前12>.<ext>`，重抓随 poster 更新并清理旧派生文件）、`inline_images[]`（`path`/`width`/`height`，宽高必须为真实像素）、`image_widths`（正文图片宽度百分比）、`render`、`site_icon`、`author_avatar`、`exif`（相机参数兜底）。
  - 标注与质量：`highlights[]`（字节偏移 `start`/`end`、`quote`、8 色 `color`、`style`、`note`、`created_at`、`prefix`/`suffix`）、`image_notes[]`（`x`/`y` 归一化 0.01–0.99、`text` ≤ 800 字）、`video_notes[]`（`video_id` 缺省归 `v0`、`at_ms`、`text`）、`rating`（0 不落盘，1–5；写入 >5 拒绝，读取钳制到 5）、`sources[]`（`ItemSourceRef{library_id,article_id,dest}`）、`failed_images[]`、`failed_images_dismissed`。
  - 视频（schema 2）：`videos[]` 是真相源，每条含 `id`（`v1`…，旧条目合成 `v0`）、`source_key`（`platform:origin+pathname`，优先 `media_url`、否则 `poster`；旧条目缺省）、`page_url`、`media_url`、`platform`、`poster`、`file`、`duration_ms`、`width`、`height`、`bytes`、`expected_bytes`、`is_gif`，以及可选内容身份 `content_sha256`（下载完成时对完整视频文件流式计算的全量 SHA-256）与 `content_bytes`（完整文件字节数，均 `#[serde(default)]`，旧库缺省按 `None` 读取）；无 `videos` 的旧视频条目由 `Item::effective_videos` 按单槽字段合成 `v0`（沿用 `files/original.mp4` 兼容槽），其内容身份回退条目级 `item.sha256` / `item.bytes`（本地 `bytes` 为 0 时 `content_bytes` 为 `None`）；释放旧单槽时先把身份固化到 `videos[0]` 再把本地 `item.bytes` 归零，历史摘要与字节数不丢。秒存只写封面与元数据，不自动下载。释放离线视频只清理本地文件并把 `file` 置空、本地 `bytes` 归零，**绝不清空** `content_sha256` / `content_bytes`、封面、正文、标注、笔记与原链接，保证后续可核对与重新下载。扫描与释放对 `item.json` 记录的本地视频路径一律先做相对路径与视频扩展名校验，再读取文件元数据，越界/非法路径不会触发库外 `stat`。
  - 实况照片：可选 `is_live_photo`（缺省 false）与 `live_photo_video`（如 `files/live.mov`）；维护打开库时会把旧版拆分的「静态图 + `#live-video` 伴生条目」合并为一条并备份索引（只读打开跳过迁移）。
  - Quiet 关联（仅文章）：可选 `quiet_doc{library,library_path,path,last_rev,last_synced_at,synced_note_ids[],pending[],pending_remote_rev,comment_ids{},excluded_note_ids[]}`，不提升 schema；`pending[]` 最多 500 条。
  - 模板：可选 `template`（购物/选型/表格剪藏模板，缺省按普通正文）。
  - AI 对话归档：可选 `chat`（缺省普通条目不落盘）。结构：`platform`（`chatgpt`｜`claude`｜`gemini`｜`deepseek`｜`doubao`｜`kimi`｜`grok`｜`perplexity`｜`qwen`）、`platform_label`、可选 `model`、`title`、规范化 `source_url`（同对话续存匹配键，去 query/hash/尾斜杠）、`scope`（`whole`｜`selected`｜`round`｜`answer`｜`clip`）、`rounds[]`（`index`、`question`、`answer[]` 块：`kind` 为 `paragraph`｜`code`｜`formula`｜`table`｜`quote`｜`source`｜`thinking`｜`image`，可带 `lang`/`collapsed`/`url`/`local_path`/`prompt`/`alt`/`width`/`height`/`title`）、可选 `clip`、`captured_at`/`updated_at`。核心以 `chat::render_markdown` 统一重渲染 `files/content.md`；`scope=whole` 同 URL 再次保存时原地合并新增轮次，旧轮次逐字保留并 `reanchor_highlights` 保住划词高亮/批注；若旧轮次仍处于流式半截（空回答，或旧块/尾块文本是本次回答的流式前缀，含本次补出的前导思考块），则用完整回答覆盖并保留旧图片本地路径；已完成且内容不同的重新生成不静默覆盖；索引撞车按完整提问身份（含提问内图片）去重或分配新 index 追加，通过提问身份命中既有轮次补全时沿用既有 index 不重复编号；仅当本地 `files/inline/…` 与远端/内联重试图片有可靠对应（旧图片块已记录同 URL 本地路径且本次未显式解析失败，或本次已解析出同一内容寻址路径）时才视为同一提问，同文字不同图片或无法证明对应时保留两轮。规范化 URL 去 query/hash/尾斜杠，但 x.com Grok 保留 `/i/grok/<conversation>` 会话 ID（`?conversation=` 归一为路径），不同会话绝不互相合并；`chat.source_url` 随续存同步规范化。续存新图与首存共用 data 图准入上限（2MB/张、单页张数）与透明占位图剔除，刷新 `inline_images`、正文配图派生槽位与 `failed_images`。
  - 未知字段：保留在 `extra` 中写回。
- **字段归属**：`item.json`（含 `videos[]` 每项）所有字段必须在 `model::ITEM_FIELD_OWNERSHIP` / `ITEM_VIDEO_FIELD_OWNERSHIP` 显式归入四类之一，并由模型归属守卫测试校验穷尽；新增字段必须同时补归属表与测试。
  - **内容事实**：条目内容本身与跨设备一致的事实——`id`、`title`、`note`、`kind`、`added_at`、`original_filename`、`ext`、`bytes`、`width`、`height`、`sha256`、`source_url`、`author`、`published_at`、`excerpt`、`reading_min`、`duration_ms`、`platform`、`media_url`、`expected_bytes`、`videos`（除 `file`）、`cover`、`cover_derived`、`inline_images`、`image_widths`、`site_icon`、`author_avatar`、`render`、`highlights`、`image_notes`、`video_notes`、`failed_images`、`failed_images_dismissed`、`deleted_at`、`exif`、`sources`、`template`、`chat`、`is_live_photo`、`live_photo_video`，以及 `schema_version`/`id` 等身份字段。
  - **共享元数据**：随库同步的组织与版本元信息——`tags`、`folders`、`favorite`、`status`、`read`、`read_progress`、`updated_at`、`rev`、`rating`、`extra`（未知字段按共享元数据保守保留）。
  - **设备本地状态**：本机指针——`source_path`（本机绝对来源路径）、`quiet_doc`（本机 Quiet 库关联）、`video_file` 与 `videos[].file`（本机已下载文件槽位）；导出默认脱敏会剔除 `source_path` 与 `quiet_doc`。
  - **派生缓存**：可由原件重算的数据——`palette`、`palette_version`（主色板及算法版本）。
- **媒体标注输入边界**：历史 `item.json` 中超过 200 条或 800 字的记录读取时原样返回、不截断不丢弃；只有新增/修改输入才校验上限，纯删除允许清理历史超限项。
- **文章正文**：`files/content.md` 必填（缺失打开文章返回 `Corrupt`）；`files/snapshot.html` 可选（缺失回退纯净阅读，清洗保留 `<head>`/`<style>`、去脚本）；正文图片引用相对条目目录的 `files/inline/<sha8>.<ext>` 或 `files/cover.<ext>`，尺寸记录在 `inline_images`，封面宽高同时写入条目 `width`/`height`。
- **作者头像**：主头像 `files/avatar.png` 新保存为 192×192 PNG（旧记录既有的 96×96 文件保持原样，不隐式回填；普通重复保存不覆盖，强制重抓才更新），X 引用作者头像 `files/quote-avatar-N.png` 保持 96×96 PNG；两者均受单文件 256KB 上限约束，不进入封面、正文配图或图库配图目录。
- **X 引用作者头像**：引用作者行末的 `<!--fullfold-quote-avatar:files/quote-avatar-N.png-->` 引用同条目内的独立 PNG 小图。旧条目与缺失文件在阅读器里显示占位。

## 4. `library.json` 与写事务

- 当前版本 `LIBRARY_SCHEMA_VERSION = 1`；`schema_version > 1` 返回 `Unsupported`。
- 字段：`schema_version`、`revision`（`u64`，缺省 0，每次实际写入提交 `+1`）、`id`（`lib_…`）、`name`、`folders[]`（`id`、`name`、`parent`、`scope`=`gallery`|`clips`、`color`=`#RRGGBB` 或 null、可选 `icon`、可选 `updated_at` 与 `deleted_at`（unix 毫秒），外加未知字段 `extra`）、`clip_tags[]`、`gallery_tags[]`、`tag_styles`（可选映射，`#[serde(default)]` 且空表不落盘）、`pending_folder_cleanup`（可选，`#[serde(default)]` 且空表不落盘，键为被删除文件夹 ID，值为 `{folders:[FolderId], items:[[ItemId, added_at_ms]]}`，记录待清理文件夹子树与受影响条目，旧库缺省为空、向后兼容），未知顶层字段保留在 `extra`。读取时自动修复缺失/自指的 `parent`，写回时保留其它字段。
- **自定义文件夹 / 标签图标（方案 A，v0.1.9 起）**：
  - 图标只存 `{"kind":"line"|"emoji","value":"..."}`，绝不存任意文件路径或 base64。`line` 的 `value` 必须在内置 42 颗线性图标白名单 `LINE_ICON_IDS` 内；`emoji` 必须是单个合法 Emoji（支持 ZWJ 组合、肤色修饰、区域旗帜、标签旗帜与键帽，拒绝 ASCII、多 Emoji 连写与超长输入）。非法图标/颜色读取时降级忽略，写入入口校验拒绝。
  - 文件夹：`folders[].icon` 可选（缺省/`null` 为默认文件夹线性图标）；`folders[].color` 沿用 `#RRGGBB`（缺省/`null` 为默认石板灰）。`folders[].updated_at` 与 `deleted_at` 为预留的同步时间戳/墓碑字段（`#[serde(default)]`，缺省不落盘）；读取与列表输出跳过 `deleted_at` 非空的墓碑文件夹，旧库缺字段无缝兼容。
  - 标签：`tag_styles` 为以归一化标签名为键的映射，值 `{id?, icon?, color?, updated_at?, deleted_at?}`（全部 `#[serde(default)]`，可选字段缺省不落盘）。`id` 预留为 `tag_<ULID>`（首次写入样式时生成并保持稳定），`updated_at`/`deleted_at` 为 unix 毫秒；删除标签不再被任何空间引用时写入墓碑（清空 `icon`/`color`、记录 `deleted_at`/`updated_at`）而不是物理删除记录。`item.json` 的 `tags` 仍为字符串数组，存储形态不变；未设置样式的标签保持默认 `#` 与中性灰。
  - 纯函数合并/迁移（`fullfold_core::icon_style`）：`migrate_tag_styles` 归一键名、降级非法 icon/color、保留墓碑；`merge_tag_styles(local, remote)` 先迁移两侧再逐键合并，同一键按较新 `updated_at` 胜出（时间相同墓碑优先，再按规范 JSON 字典序确定性取大，结果与输入顺序无关），删除墓碑永不物理丢失。
- **统一图库锁与跨进程写事务（`library_txn.rs`）**：条目、`library.json` 元数据与索引维护共用 `<meta>/index.db-library.lock`（位于可删重建的 `index.db-*` 派生前缀下，不进真相源快照；锁文件长期保留，进程退出自动释放）。写路径固定锁顺序：实例写锁 → 图库锁 `index.db-library.lock` → 若旧 `<meta>/library.lock` 已存在则兼容获取 → 随后才访问内存元数据与索引；旧 `library.lock` 仅兼容保留，新代码不创建。所有入口（桌面端/CLI/核心库）修改 `library.json` 时从磁盘最新版本重放，并在 `library.id` 变化、磁盘 `revision` 回退、同一字段/文件夹子树/标签被并发修改时返回 `CoreError::Locked`，不覆盖并发写入；仅内容实际变化时提交并递增 `revision`。维护打开在打开阶段即获取该锁（锁文件不存在时创建），`open_read_only` 不创建任何锁文件。
- **文件夹删除与清理续作**：删除文件夹在写事务内把整个子树从 `folders[]` 移除，并把 `{folders, items}` 登记到 `pending_folder_cleanup[id]`，随后逐条清理条目的 `folders` 引用并更新/删除索引行。条目目录已缺失视为已清理（删除残留索引行）；条目暂不可读写或损坏时保留在待办中，后续维护打开或对同一 ID 重试删除会继续清理；全部完成后移除待办并清理索引中的文件夹分配。清理条目失败不阻断图库打开。
- `item.json` 的写回同样受写锁与原子写保护；条目目录用 `<meta>/staging/<id>/item` 组装后整体发布，避免半成品可见（见第 6 节）。

## 5. 打开模式（只读 / 维护）

- `Fullfold::open` / `open_named`（维护打开）：创建缺失元数据/缓存/回收站目录，初始化或读取 `library.json` 并获取统一图库锁 `index.db-library.lock`（旧 `library.lock` 仅在已存在时兼容获取），执行暂存回收；若索引不存在、`dirty` 或条目证据未验证则从真相源重建（保留正文回填状态），随后续作 `pending_folder_cleanup`、旧版实况拆分迁移与视频下载残留回收。`open_named` 的 `name` 仅用于新建库。写方法可用。
- `Fullfold::open_read_only`（只读打开）：要求已有 `library.json`；**不创建任何目录、锁文件，不写盘**；跳过迁移、暂存回收、文件夹清理续作与视频下载回收。磁盘索引仅在 `meta.schema_version` 为当前版本、非 `dirty` 且条目证据已验证（`meta.max_item_schema_version` 有效、`meta.item_schema_scan_incomplete = "0"`、`item_schema_files` 文件戳与当前条目目录集合完全一致）时复用；否则在内存中重建索引供查询，不写回磁盘。任何写入/缓存清理入口在只读实例上返回 `CoreError::Unsupported`。
- **条目 schema 证据与校验**：`item_schema_files` 只记录读取成功的条目（路径、条目 ID 与由 `item.json` 大小/文件 mtime/所在目录 mtime 组成的文件戳）；读取失败或普通坏条目跳过、不记录证据，并置 `meta.item_schema_scan_incomplete = "1"`，维护打开后续会重试。维护打开遇到索引缺失、`dirty`、标记缺失/异常、文件戳或条目文件集合变化时触发一次真相源复核扫描，以实际可读条目重算 `max_item_schema_version` 与文件戳；陈旧过高的 `max_item_schema_version` 不会被直接当作事实拒开，而是令证据失效并触发复核，只有实际扫描发现更高版本 `item.json` 才返回 `Unsupported` 拒开（维护打开重建后纠正陈旧标记）。写路径取得写锁后也会复核索引标记，索引标记高于当前支持版本时拒绝写入。外部绕过 Fullfold 改写 `item.json` 且刻意保留路径、大小与相关时间戳时热打开不会发现，需显式 `rescan` 才保证重新校验。
- 更高版本 `item.json` / `library.json` 必须报 `Unsupported` 拒开，不能把图库伪装成空库并覆盖索引。

## 6. 暂存、锁与保守回收

- 所有新条目在 `<meta>/staging/<id>/` 下创建：先取 `<meta>/staging.lock`，创建 `<id>/` 目录与 `owner.lock`（写入 `{pid, created_at_ms, task}` 并持有 OS 独占锁作为进程存活租约），随后在 `<id>/item/` 组装载荷并发布为最终条目目录。发布时同样持有 `staging.lock`，先释放租约再移动载荷；`Drop` 清理残留载荷与目录。
- **维护回收（`staging::recover`）**：在 `staging` 与旧版 `tmp` 目录上获取 `staging.lock` 后清理：有 `owner.lock` 且能取得其非阻塞独占锁的目录 = owner 进程已退出 → 删除整目录；有 `owner.lock` 但锁仍被占用 = 活跃任务（无论 mtime 多老）→ 保留；无 `owner.lock` 的目录/文件或旧 `tmp` 条目只在全部内容 mtime 均 ≥ 7 天时视为遗留垃圾删除，不按 PID 判活。
- 只读打开不触发上述回收，避免误删其它进程正在使用的暂存。

### 云同步协议版本与精确清空

- 远端 `library.json`、批次与设备进度都携带 `protocol`；同步只支持协议 `2`（v2）。新建云库（含桌面应用入口）和本地首次启用都直接使用 v2；不再保留 v1 兼容或迁移路径，旧 v1 远端、批次、进度与本地同步状态都会被明确拒绝，旧格式测试云库/同步状态应直接删除。清空同步、恢复引用与跨端清空操作都属于 v2。
- 协议 v2 新增保留变更 `ChangeBody::Purge { operation_id, item_ids }`（保留 ID `__purge__`，`operation_id == change_id`，`item_ids` 为去重排序的精确条目 ID 集，单次上限 10000）。发送端清空回收站前把实际要删除的 ID 集写入本地待发清空操作；重试沿用同一操作 ID，部分删除失败只从集合移除未删 ID；本地删除后清除这些条目的待发/隔离/脏标记，但不永久删除任何远端对象。
- 接收端应用远端清空时不复活条目：目标条目仍有本地未同步待发时，先把完整条目目录原子保存到 `.fullfold/sync/purge-conflicts/<sha256(operation_id)>/<item_id>/`（保持原相对路径并写 `manifest.json` 记录每个文件路径/SHA-256/字节，根目录写入 `README.txt` 取回说明）；保稿失败则不删除条目、不推进游标，修复后重试以最新条目快照原子替换同一目录，不重复生成冲突稿且不丢失失败后的新编辑；成功后从本机在用区/回收站与索引移除该批精确 ID，并登记本地清空墓碑防止迟到变更复活。
- 分批收取因共享预算暂停且未收齐时，`PullReport`/`CloudSyncSummary` 返回仍待拉取的 `remaining_batches` 与 `remaining_recovery`，桌面设置页提示剩余任务并在下一次自动检查或手动同步继续。
- 清空出队前对账：本地 `pending` 中的 `__purge__` 只是候选集合，发送任何清空批次前（以及打开/崩溃恢复时）按 `local_purge:<id>`、`local_purge_added_at:<id>` 与本地索引行、回收站目录、规范目录实际存在性核对；只有索引行、回收站目录和规范目录都已不存在的 ID 才留在待发清空集合中，仍存在、文件索引不一致或读取失败的一律剔除并保留原条目/残留文件，绝不把尚未成功清空的条目发给对端。对账清理已确认清空条目的单条待发/隔离/脏标记，保留清空操作稳定 `stamp`/`operation_id`，部分剔除后仍复用同一操作 ID；每次发布前都重新对账，重试不重复发送、不生成重复冲突稿、不复活条目，且仍不删除任何远端原件。
- 清空提交与物理清理解耦：本机 `empty_trash` 及远端清空接收都不再对用户可见条目目录直接递归删除，而是在同卷 `.fullfold/` 内把唯一可见条目目录（回收站 `<id>` 或规范目录）原子改名到 `.fullfold/purge-residue/<id>` 作为提交点；改名成功即视为条目已离开可见位置并进入可恢复提交，之后才删索引行、清理待发/隔离/脏标记，并仅对隔离残料目录执行物理删除。崩溃落在改名前后、改名后登记前或物理删除中断时，重启按 `pending __purge__` + 隔离目录/可见目录/索引对账：残料存在且可见路径已空即补完本地清理并按真实稳定 ID 发送；改名失败或目录不完整的条目保留完整原条目与待发稿、沿用失败提示并可重试，Windows 文件占用等改名失败不改动回收站内容。隔离目录清理只遍历本次成功清空的 `.fullfold/purge-residue/` 且再次核对索引/回收站/规范目录均不在；不扫描、不清理、不迁移 `.fullfold/trash/` 下旧残缺目录，也不删除任何云端对象；接收端复用同一提交与清理机制，保稿仍先于改名且重试不重复生成冲突稿。

### 清空后的云同步原稿

收到本机已清空条目的对端更新时，Fullfold 将可核实的原件保存在图库的 `.fullfold/sync/purge-recovery/`，条目不会重新加入图库。按 `manifests/` 中的 `change.item_id` 和 `change.change_id` 找到目标版本，将 `attachments` 中每个文件从 `objects/<sha256>` 复制到新建空目录里的对应 `path`。保留 `files/` 的相对路径，打开 `files/content.md` 时才能找到其配图。所有非纯移入回收站的更新（含纯标题、标签、正文、配图）都携带完整同版恢复引用（新协议 v2 清空与本机待发保稿共用该引用）；接收端只在本地已清空条目的恢复批量下载时按共享预算核对原件，纯标题推送不重传正文附件（旧批次缺少该字段时只保留本批次明确变化的可核实文件并标记不完整）。一次 `sync_pull` 内普通增量预取、清空恢复与已有持久待补共用同一份下载预算（对象数量与总字节实际读取量），跨批次、跨设备与跨待补任务都不重置上限；成功与错误响应正文的所有实际读取（含诊断前缀与内部流式重试已读部分）都计入同一字节余额。成功对象按剩余预算有界读取，声明长度超限时仅凭元数据拒绝；无 `Content-Length` 的分块响应恰好读满余额时不再多读探测字节，交由调用方按原件声明长度与 SHA-256 校验通过边界，短或损坏内容仍拒绝。错误响应为识别协议错误码（如 `ExpiredToken`、`AccessDenied`、`NoSuchBucket`、`NoSuchKey`）读取的诊断前缀同时受固定上限（WebDAV 64 KiB / S3 16 KiB）与本次剩余字节封顶，实际字节回报共享预算；余额不足以完整读取以可靠判断时返回延期并保留批次/待补下一轮继续，不截断误判、不读取整包，并保留原有退避与认证失败语义。内部网络重试前一次已读字节先扣同次余额，重试只能用剩余额度，不足时保存已消费计量并延期。错误结果同样带真实消耗字节（`get_bounded_with_usage`），生产包装层原样转发；任何错误在下一请求前先扣字节与请求数，认证失效或带 `Retry-After` 的错误在待补队列和外层同步都立即终止，不再发起后续普通设备批次请求或推进游标；其余首个错误保留且后续任务只能用剩余额度。HTTP 401 以状态优先可靠判为认证失败；S3 403/404 需读错误码而余额不足时延期，下一轮余额恢复后到达真实错误。预检从批次开始就区分必须落盘的普通附件与仅用于恢复的引用：先按剩余额度完成所有普通对象的校验，再处理清空条目的恢复引用，不依赖批次内条目顺序；同一哈希也被普通条目引用时按普通对象处理并只读取一次。增量预检阶段若已清空条目的增量附件因诊断余额延期且同批有其他可落盘变更，沿用恢复待补：先在清单记录准确变更与 `pending` 项，再落盘普通对象并推进游标，重启后只补未完成原件，普通原件不重复下载也不留存额外无限副本。自定义存储必须自行实现有界读取，默认实现明确返回不支持，禁止先整包读取再截断记账。404 缺失、短声明、超大/损坏与经传输但校验失败的对象都按实际读取计入预算，已落盘且校验通过的对象跨分段/重试复用。预算不足时：纯恢复批次把进度保存在 `progress/` 并暂停游标；含普通可落盘变更的混合批次在推进游标前先把准确原始变更、已核验对象与待补原件写入清单（`complete=false`，未完成项 `reason=pending`）及 `retry/` 持久待补记录，再应用普通变更并推进游标，下一轮只补下未完成原件，不重复下载已落盘普通对象。普通增量、设备与待补之间按轮次交替优先，避免高负载普通同步永久饿死已到期恢复，也避免待补抢光后续剪藏。源批次引用但远端缺失或损坏的对象列入 `missing`（含 `path`、`sha256`、`bytes` 与 `reason`：`missing`/`invalid`/`pending`），仍写入可用原件并置 `complete=false`，条目保持清空且后续无关批次继续同步；同时写入 `retry/` 持久待补记录，下次正常同步用同一共享预算重试这些缺失对象（不新增常驻轮询、不扫描历史图库或清单；断线等临时错误保留原清单与待补记录并报错，重启后幂等续补）。远端补齐后清单恢复为同版完整清单并移除待补记录。不含 `recovery_attachments` 的旧批次只把本次明确变化的附件写入清单并置 `complete=false`；`complete` 为 `false` 或缺失时，清单只用于提取可核实文件，缺失的原稿内容无法由该批次确定。 恢复目录同时写入 `README.txt`，逐步说明如何按清单把 `objects/<sha256>` 复制到新目录的对应 `path` 取回正文和配图，以及缺失项如何辨认。

## 7. 视频下载租约与回收站一致性

- **下载租约与工作目录**：同一条目同一时刻只允许一个活跃下载。租约工作目录位于 `<meta>/cache/video-downloads/<条目ID>/<token>/`（`<token>` 形如 `download_<26位>`），目录内 `owner.lock` 持有 OS 独占锁作为进程存活租约，进程退出/崩溃时由 OS 自动释放。条目 `files/.download.lock` 只保存当前 token 文本作为关闭状态的哨兵，不在条目目录树内长期持有打开句柄，因此条目目录在 Windows 上仍可整体移动；下载正常结束清理工作目录与哨兵，移入/恢复回收站成功后也会移除旧哨兵。
- **判活、接管与回收**：以 `try_lock(owner.lock)` 判活，不依赖 mtime 超时——活跃租约即使文件时间戳很旧也不会被抢清或清理；无 `owner.lock`、锁可取得、旧格式残留（`files/.video-dl*`、无锁哨兵、`.part`/`.ytdl` 临时文件）可回收。新下载先回收同条目无锁工作目录并创建新 token 目录/租约，再原子写 `.download.lock`；旧租约失去哨兵归属后不能发布或清理新任务产物。维护打开与 `clear_cache` 会回收非活跃下载工作区、哨兵与 `.part`/`.ytdl` 残留，但保留活跃租约工作区。
- **发布一致性**：下载完成后在写锁内复验条目仍在原位置、未进入回收站、目标视频来源（`page_url`/`media_url`）未变更且 `.download.lock` 仍属于当前 token，随后才原子替换目标视频文件。跨目录改名受限时，在写锁外把产物复制到目标目录的 `.part` 临时文件，再重新取得写锁复验上述条件后，在同一目录内原子改名发布；失败或取消不留下可播放文件。
- **回收站移动一致性**：移入与恢复回收站都先移动条目目录，再写入目标位置的 `item.json` 状态（`deleted_at`）并更新索引；修改前先标记 `dirty`。目录移动失败时保持原字节与索引不变；`item.json` 写入失败时搬回原目录并恢复原状态，若搬回/回滚也失败则保留 `dirty` 供下次打开重扫。崩溃发生在移动目录之后、写 `item.json` 之前时，下次维护打开按 `dirty` 重扫：位于 `trash/` 下的条目即使 `item.json` 尚无 `deleted_at` 也按已删除处理（索引补记删除时间），以磁盘位置为准恢复一致。

## 8. 派生索引与缓存

- `.fullfold/index.db`：SQLite WAL + FTS5；`meta.schema_version` 当前为 `14`。索引表（`items`、`item_colors(kind,family,l)`、`item_sources`、`clip_image_rows`、`clip_article_cache`、`items_fts`、`items_fts_body`、`body_rows`、`item_schema_files(path,item_id,stamp)` 等）全部由磁盘真相源推导；`meta` 保存 `schema_version`、`dirty`、`item_schema_scan_incomplete`、`max_item_schema_version`、`body_backfill_done`、`body_backfill_cursor` 等标记。
- **索引校验与重建**：维护打开在索引缺失、`dirty`、版本/表不符或条目证据未验证时从磁盘 `item.json` 全量重建；只读打开仅在版本当前、非 `dirty` 且证据已验证时复用磁盘索引，否则在内存重建且不写盘。扫描时只有读取成功的条目才记录 `item_schema_files` 文件戳并参与 `max_item_schema_version`；读取失败条目跳过、不记录证据，并置 `item_schema_scan_incomplete = "1"`（维护打开下次重试），索引插入失败置 `dirty = "1"`。标记缺失、文件戳或条目文件集合变化会触发一次真相源复核；陈旧过高的 `max_item_schema_version` 不作拒开依据，只有实际扫描发现更高版本 `item.json` 才 `Unsupported` 拒开。正常写入前先置 `dirty`，成功后按原状态清除；`rescan` 强制全量重建并重置正文回填。外部绕过 Fullfold 改写且保留路径、大小与相关时间戳时热打开无法发现，需显式 `rescan`。索引损坏按实现返回 `Corrupt` 或重建，但绝不改写 `item.json`。
- **正文回填状态**：维护打开的重建保留 `body_backfill_done` 及已建立的 `body_rows` 正文行（已完成时正文全部重建；未完成时从表头扫描并按 `body_rows` 跳过已覆盖条目，回填进度不丢失）；主动 `rescan` 清空副表并重置完成标记/游标重新分批回填。
- 缩略图缓存：`<meta>/cache/thumbs/v2-<key>-<mtime>-<px>.jpg|png`（`key` 为 sha256 / `vid-<id>` / Quiet 路径哈希），`px` 只接受 256/512/1024（就近取整）；不透明图输出 JPEG 质量 80，含真实透明像素的图（PNG/WebP/SVG 等）预乘 alpha 缩放后输出带透明通道的无损 PNG；同名并发请求串行化。文章卡片封面另存独立键 `v2-<key>-<mtime>-card2-1024.jpg|png`（仅 512 请求槽位）：从预览源原件先居中裁 2.5:1 横幅再按 1024 宽等比缩小（横向封面不裁、小图不放大、真透明输出 PNG），旧 `-card512` 缓存不再解析命中并按需重建。版本段 `v2` 使存量黑底旧 `.jpg` 缓存自动失效并按需重生成。同目录 `.by-item/<item_id>-<px>.path` 是带版本的可校验路径索引（`ff-thumb-hint-v4`；库 ID、条目 ID、px、最终缩略图文件名、源文件相对路径/长度/mtime；命中前逐项校验并 `is_file`，文章封面 512 槽位不接受普通 512 缩略图登记或命中，失效或损坏即拒绝清理）；旧 `ff-thumb-hint-v3` 索引一律拒绝并在首次显示时按需重建；重抓/换封面/视频下载/删除/换库时清理，随 `thumbs/` 整目录删除重建且有界裁剪。
- 其它可删缓存：`<meta>/cache/apple-photos/{thumbs,previews}`、`<meta>/cache/video-thumbs`、`<meta>/cache/videos`、`<meta>/cache/external-search.db`（`meta.schema_version = "1"`，外部搜索派生索引）、`<meta>/cache/video-downloads/<条目ID>/<token>/`（视频下载租约与工作区：活跃 `owner.lock` 租约受保护，进程退出后可回收，见第 7 节）。缓存有容量上限（Apple/视频缩略图合计 128 MiB；预览/视频临时合计 512 MiB）并按 mtime 确定性裁剪；`clear_cache` 只清上述可重建目录，并回收非活跃视频下载工作区与临时文件（保留活跃租约）。
- 设置「磁盘空间」安全清理（与 `clear_cache` 分离）：仅清理 `cache/apple-photos/{thumbs,previews,videos}`、`cache/video-thumbs`、废弃的 `cache/apple-photos/live`、非活跃 `cache/video-downloads/<条目ID>/<token>/` 工作区，以及条目目录（含回收站条目）中不属于活跃租约的 `files/.video-dl*`、`files/.download.lock` 与 `.part`/`.ytdl` 残片；跳过符号链接、`.tmp` 与活跃 `owner.lock` 租约。主图库 `cache/thumbs/` 只读计入 `DiskSpaceReport.library_thumbs_bytes`（标注「自动管理」），不提供设置页清理入口。设置页离线视频一行只展示总占用与「管理视频…」入口，点开独立居中管理弹窗按单条/批量释放；`DiskSpaceReport.offline_videos` 列出所有本地存在的离线视频并标注保护类别（本地导入唯一原片 / 实况伴生视频 / 共享引用 / 来源不明），其中真实实况照片条目不伪造 `videos[]`，由扫描补充 `live_photo_video` 指向的伴生视频并固定 `video_id = "live"` 纳入列表与 `offline_video_bytes()`，受保护项不可选不可释放。旧单条「删除本地视频（仅保留封面）」同样复用保护判定，拒绝删除本地导入原片、实况伴生视频与共享引用。
- 启动闪退兜底文件（位于日志目录，不进图库）：`running.sentinel` 正常启动写入、正常退出/关窗/系统退出放行删除，残留哨兵或 `last_crash.json` 在下次启动消费并提示；Unix（Linux 使用现有 `libc`，其它 Unix 以原生 FFI）安装 SIGTERM/SIGINT 处理器，只做 async-signal-safe 的 `unlink` 预登记哨兵并重发原信号保留终止语义，正常退出与 `unlink` 幂等并存；`last_crash.json` 由 panic 钩子原子写入且只保留最近一次，仅含 6 个脱敏字段（`app_version` / `os_version` / `thread` / `location` / `sanitized_message` / `timestamp`），不含家目录、绝对路径、用户名、图库标题/路径、文件名、正文或环境变量（路径按整体消费，支持 Windows 盘符/UNC、Unix 绝对路径、`~`、`file://` 等 URI、含空格目录与未知扩展名，仅保留 `crates/...`/`src/...` 相对源码位置）；wasm 网页演示的日志、哨兵与崩溃生命周期全部为 no-op，不调用 `temp_dir`/文件系统；`fullfold.log` 超过 5 MiB 单次轮转为 `fullfold.log.1`。
- `dev-samples.json`（`schema=1`）：仅开发版样例清单，记录 `version`、`items[]` 与 `video/skipped` 状态，作为重置样例的唯一依据。

## 9. `external-tags.json`（外部文件夹标签）

- 路径 `<meta>/external-tags.json`（`TAG_STORE_FILE`），`TAG_STORE_VERSION = 1`。损坏或版本未知返回错误且不自动清空重写。
- 结构：`{ "schema_version": 1, "sources": { "fes_<32hex>": { "images": { "<相对路径>": { "tags": ["…"], "sha256": "…", "bytes": 0, "mtime_ms": 0 } } } } }`。
- 来源标识 `fes_<32hex>` 由规范化挂载根路径的 SHA-256 前 128 位生成，**不保存外部绝对路径**；匹配时同时核对内容 SHA-256（内容变化/缺失/云占位时隐藏旧标签但不删除记录）。只读外部目录，绝不写入或修改外部文件；Apple 照片不进入该索引。

## 10. Quiet 版本、导出与跨端约定

- 文章版本快照位于条目目录 `versions/<13位毫秒时间戳>-<rev>.md`（rev 清洗后取前 12 位字母数字，空则 `version`），首行固定为 `<!-- fullfold-quiet-version {"rev":…,"synced_at":…,"doc":…,"backup":…} -->`，随后空行与 Markdown 正文；每条目最多保留 30 份且总量 ≤ 64 MiB。
- Quiet 导出含 DocxXML（四色高亮映射与批注清单）与 Markdown 两种形态；资源从 `inline_images`/`cover`/正文引用收集并重命名为 `.assets/…`，不修改条目内原文件。Obsidian 导出为可选目录导入，不改动原图库布局。
- 实况照片、视频与标注均复用条目目录内相对路径，不新增顶层目录；跨端（桌面 / CLI / Wasm 演示 / 扩展）共享同一 `item.json` 字段语义，Wasm 演示使用内存 `Backend` 不落盘。

## 11. 图库迁移与整库导出

- **共享排除表（`sync_manifest`）**：`PathClass` 分四类——`Truth`（`item.json`、`files/**`、`library.json`、`external-tags.json` 等真相源）、`Derived`（`index.db*`、`cache/**` 等可删重建派生层）、`LocalState`（`staging/**`、回收站/下载锁等本机运行态）、`Secret`（`.fullfold/bridge.json` 等含令牌文件）。`is_excluded_path` 严格排除 `.fullfold/`（含旧 `.tuxia/`）与 `bridge.json`、`index.db*`、缩略图缓存、下载锁（`.download.lock`）、暂存（`staging/`、`cache/`、`thumbs/`）及系统垃圾/临时文件；`scan_tree` 跳过符号链接并按归一化路径确定性排序，全文件 SHA-256 以 2 MiB 流式缓冲计算（禁止整文件读入）。导出包的 `manifest.json` 与 `checksums.sha256` 复用同一扫描与校验函数。
- **多层文件夹导入**：递归遍历源目录（不跟随符号链接，跳过 `.DS_Store`/`Thumbs.db`/`desktop.ini`/隐藏垃圾与暂存残片），按相对目录幂等创建嵌套文件夹（同名同父复用），2 MiB 流式复制并同时计算 SHA-256，默认跳过重复内容；源目录只读，绝不改写原文件。云占位（macOS `.icloud`、Windows 离线/回忆属性重解析点）与不支持格式温和记入问题明细，不中断整批。取消保留已成功项，不回滚整批。
- **Eagle 全量迁入**：只读解析 `.library/metadata.json` 文件夹树与 `images/<id>.info/metadata.json`（`name`/`tags`/`folders`/`annotation`/`url`/`star`/`isDeleted`），默认跳过 `isDeleted: true` 回收站条目；在指定或 Eagle 库名根文件夹下还原完整文件夹树，保留标签、备注、来源链接与 1–5 星评分；原件以流式复制 + SHA-256 去重，绝不写入 `.library`。
- **整库无锁定导出**：导出过程不获取图库写锁、不改写源库；最终包在目标同级临时目录 `.<name>.tmp-<ulid>` 组装完成后原子改名发布（目标非空时自动在目标下新建唯一 `Fullfold-导出-<stamp>` 子目录）。布局：
  - `library/YYYY/YYYY-MM/<id>/`：原始条目目录（原件与 `files/**`，剔除派生/暂存/锁文件）+ 脱敏 `item.json`（默认剔除本机绝对 `source_path` 与 `quiet_doc`）；
  - `markdown/<清洗后的文件夹路径>/<清洗后的标题>-<id8>.md`：通用可读层（可关闭），正文/备注/高亮/图片与视频标注齐全，图片与媒体使用相对路径且可直接打开；路径分段跨平台清洗非法字符、Windows 保留名与 260 字符路径上限；
  - `manifest.json`：`schema = "fullfold-export/1"`、`export_complete: true`、导出时间/生成器、库信息、选项回显、统计、`folders`、扁平 `tags`/`tag_styles`（不硬编码 gallery/clips 分区）、`items[]`（含 `updated_at`/`rev`、`library_dir`/`item_json`/`markdown_path`/`files`）、`files[]`（`SyncEntry` 路径/分类/字节/ SHA-256）与 `warnings`；
  - `checksums.sha256`：除自身外全部导出文件的 `sha256sum` 兼容清单，可用 `sync_manifest::verify_checksums` 100% 校验；
  - `README.md`：给人看的导出包说明；
  - 可选同级 `<导出目录名>.zip`（纯 STORE 无外部依赖，内容与目录一致）。
  - 取消时清理临时目录与临时 ZIP，不留下半成品；错误同样清理临时产物。

## 11.1 兼容与演进规则

1. 新增可选字段必须 `#[serde(default)]` 且旧库缺省可读；删除/改义字段才提升 `schema_version`。
2. 更高版本 `item.json` / `library.json` 必须拒读（`Unsupported`），不得静默跳过或覆盖。
3. 派生索引 schema 变化由打开时自动重建兜底；历史代际夹具见 `crates/core/tests/fixtures/legacy_libraries/` 与 `legacy_upgrade_baseline.rs`。
4. 仓库内置 100% 合成轻样本库 `shared-mock/` 是格式活样例（含中英文图片/文章/视频/标注/文件夹/标签），修改格式后同步刷新并以 `python3 scripts/shared_mock.py --check` 校验。

## 12. 重抓原子提交、封面派生与迁移恢复

- **重抓原子提交**：覆盖式重抓先在同一卷的 `.fullfold/recapture-stage-<stamp>/` 组装并校验完整新版本（含旧 `files/` 副本与新资源/正文/快照/元数据），校验通过后以目录切换提交；`.fullfold/recapture.journal` 与 `.recapture-prev-<stamp>/` 保留上一版指针，备份包含完整 `files/` 与 `record.json`。journal（`format: 2`）记录待提交 `content.md` 与 `item.json` 的哈希（`content_sha256` / `item_sha256`）及 `had_old_files`；恢复时只有两者都与当前文件一致才判定已提交，缺判据的旧 journal 保守按未提交回滚。回滚失败（删除/改名失败或 `files` 非目录）保留 journal、prev 与 stage 供下次重试，成功或确认已提交后才删除 journal。维护打开自动回滚未完成交换，只读打开不动任何文件；提交后的正文与摘要重建搜索索引。
- **视频稳定身份**：扩展生成 `videos[].source_key`（见 `item.json`）；核心重抓按 `source_key` 匹配旧视频，旧条目无 `source_key` 时才回退规范化 `media_url`。无法匹配的旧视频保留旧 ID、文件与 notes；未知新视频分配不冲突的新 `vN`，并单遍重写正文 `<video data-ff-id>`；顺序只决定排版。
- **实况照片迁移**：完整原条目先备份到 `.fullfold/backups/live-photo-migration-<stamp>/`（含 `record.json`），旧视频目录移入同备份的 `legacy/<id>/` 后再合并；备注按内容与身份逐条合并，冲突保留不丢，记录可支持重跑。旧版已入库且超过 24MB 的伴生视频跳过迁移并保留原拆分条目与文件（可诊断告警），迁移内部失败也不会阻断图库打开；新导入仍执行 24MB 上限校验并回报部分失败。
