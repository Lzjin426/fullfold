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
  - 组织：`kind`（`image`｜`article`｜`video`，非法/缺失按 `image`）、`status`（`inbox`｜`filed`｜`archived`，缺失按 `filed`）、`note`、`tags`（小写去重排序）、`folders`（`FolderId` 数组，自动去重）、`favorite`、`read`、`read_progress`（0.0–1.0）、`deleted_at`（RFC3339 或 null）、`updated_at`（RFC3339 UTC，最近一次用户可见写入时间，旧条目缺省）、`rev`（`u64`，每次用户可见写入 `+1`，缺省 0 不落盘）。所有用户可见写入（含 `Patch`、批量导入、文件夹/标签/评分/标注保存）统一经 `write_item_json` 的 touch 入口更新 `updated_at`/`rev`，供 v0.1.10 云同步比对。
  - 媒体：`palette`（最多 8 个 `#RRGGBB`）、`palette_version`（0=旧算法，后台回填当前版本）、`source_path`、`source_url`、`author`、`published_at`、`excerpt`、`reading_min`、`duration_ms`、`expected_bytes`、`platform`、`media_url`、`video_file`、`videos[]`、`cover`、`cover_derived`（true 表示 `cover` 是视频 poster 的内容寻址派生文件 `files/cover-<sha256前12>.<ext>`，重抓随 poster 更新并清理旧派生文件）、`inline_images[]`（`path`/`width`/`height`，宽高必须为真实像素）、`image_widths`（正文图片宽度百分比）、`render`、`site_icon`、`author_avatar`、`exif`（相机参数兜底）。
  - 标注与质量：`highlights[]`（字节偏移 `start`/`end`、`quote`、8 色 `color`、`style`、`note`、`created_at`、`prefix`/`suffix`）、`image_notes[]`（`x`/`y` 归一化 0.01–0.99、`text` ≤ 800 字）、`video_notes[]`（`video_id` 缺省归 `v0`、`at_ms`、`text`）、`rating`（0 不落盘，1–5；写入 >5 拒绝，读取钳制到 5）、`sources[]`（`ItemSourceRef{library_id,article_id,dest}`）、`failed_images[]`、`failed_images_dismissed`。
  - 视频（schema 2）：`videos[]` 是真相源，每条含 `id`（`v1`…，旧条目合成 `v0`）、`source_key`（`platform:origin+pathname`，优先 `media_url`、否则 `poster`；旧条目缺省）、`page_url`、`media_url`、`platform`、`poster`、`file`、`duration_ms`、`width`、`height`、`bytes`、`expected_bytes`、`is_gif`，以及可选内容身份 `content_sha256`（下载完成时对完整视频文件流式计算的全量 SHA-256）与 `content_bytes`（完整文件字节数，均 `#[serde(default)]`，旧库缺省按 `None` 读取）；无 `videos` 的旧视频条目由 `Item::effective_videos` 按单槽字段合成 `v0`（沿用 `files/original.mp4` 兼容槽），其内容身份回退条目级 `item.sha256` / `item.bytes`（本地 `bytes` 为 0 时 `content_bytes` 为 `None`）；释放旧单槽时先把身份固化到 `videos[0]` 再把本地 `item.bytes` 归零，历史摘要与字节数不丢。秒存只写封面与元数据，不自动下载。释放离线视频只清理本地文件并把 `file` 置空、本地 `bytes` 归零，**绝不清空** `content_sha256` / `content_bytes`、封面、正文、标注、笔记与原链接，保证后续可核对与重新下载。扫描与释放对 `item.json` 记录的本地视频路径一律先做相对路径与视频扩展名校验，再读取文件元数据，越界/非法路径不会触发库外 `stat`。
  - 实况照片：可选 `is_live_photo`（缺省 false）与 `live_photo_video`（如 `files/live.mov`）；维护打开库时会把旧版拆分的「静态图 + `#live-video` 伴生条目」合并为一条并备份索引（只读打开跳过迁移）。
  - Quiet 关联（仅文章）：可选 `quiet_doc{library,library_path,path,last_rev,last_synced_at,synced_note_ids[],pending[],pending_remote_rev,comment_ids{},excluded_note_ids[]}`，不提升 schema；`pending[]` 最多 500 条。
  - 模板：可选 `template`（购物/选型/表格剪藏模板，缺省按普通正文）。
  - AI 对话归档：可选 `chat`（缺省普通条目不落盘）。结构：`platform`（`chatgpt`｜`claude`｜`gemini`｜`deepseek`｜`doubao`｜`kimi`｜`grok`｜`perplexity`｜`qwen`）、`platform_label`、可选 `model`、`title`、规范化 `source_url`（同对话续存匹配键，去 query/hash/尾斜杠）、`scope`（`whole`｜`selected`｜`round`｜`answer`｜`clip`）、`rounds[]`（`index`、`question`、`answer[]` 块：`kind` 为 `paragraph`｜`code`｜`formula`｜`table`｜`quote`｜`source`｜`thinking`｜`image`，可带 `lang`/`collapsed`/`url`/`local_path`/`prompt`/`alt`/`width`/`height`/`title`）、可选 `clip`、`captured_at`/`updated_at`。核心以 `chat::render_markdown` 统一重渲染 `files/content.md`；`scope=whole` 同 URL 再次保存时原地合并新增轮次，旧轮次逐字保留并 `reanchor_highlights` 保住划词高亮/批注；若旧轮次仍处于流式半截（空回答，或旧块/尾块文本是本次回答的流式前缀，含本次补出的前导思考块），则用完整回答覆盖并保留旧图片本地路径；已完成且内容不同的重新生成不静默覆盖；索引撞车按提问去重或分配新 index 追加。规范化 URL 去 query/hash/尾斜杠，但 x.com Grok 保留 `/i/grok/<conversation>` 会话 ID（`?conversation=` 归一为路径），不同会话绝不互相合并；`chat.source_url` 随续存同步规范化。续存新图与首存共用 data 图准入上限（2MB/张、单页张数）与透明占位图剔除，刷新 `inline_images`、正文配图派生槽位与 `failed_images`。
  - 未知字段：保留在 `extra` 中写回。
- **字段归属（v0.1.10 云同步）**：`item.json`（含 `videos[]` 每项）所有字段必须在 `model::ITEM_FIELD_OWNERSHIP` / `ITEM_VIDEO_FIELD_OWNERSHIP` 显式归入四类之一，并由模型归属守卫测试校验穷尽；新增字段必须同时补归属表与测试。
  - **内容事实**：条目内容本身与跨设备一致的事实——`id`、`title`、`note`、`kind`、`added_at`、`original_filename`、`ext`、`bytes`、`width`、`height`、`sha256`、`source_url`、`author`、`published_at`、`excerpt`、`reading_min`、`duration_ms`、`platform`、`media_url`、`expected_bytes`、`videos`（除 `file`）、`cover`、`cover_derived`、`inline_images`、`image_widths`、`site_icon`、`author_avatar`、`render`、`highlights`、`image_notes`、`video_notes`、`failed_images`、`failed_images_dismissed`、`deleted_at`、`exif`、`sources`、`template`、`chat`、`is_live_photo`、`live_photo_video`，以及 `schema_version`/`id` 等身份字段。
  - **共享元数据**：随库同步的组织与版本元信息——`tags`、`folders`、`favorite`、`status`、`read`、`read_progress`、`updated_at`、`rev`、`rating`、`extra`（未知字段按共享元数据保守保留）。
  - **设备本地状态**：不随云同步扩散的本机指针——`source_path`（本机绝对来源路径）、`quiet_doc`（本机 Quiet 库关联）、`video_file` 与 `videos[].file`（本机已下载文件槽位）；导出默认脱敏会剔除 `source_path` 与 `quiet_doc`。
  - **派生缓存**：可由原件重算的数据——`palette`、`palette_version`（主色板及算法版本）。
- **媒体标注输入边界**：历史 `item.json` 中超过 200 条或 800 字的记录读取时原样返回、不截断不丢弃；只有新增/修改输入才校验上限，纯删除允许清理历史超限项。
- **文章正文**：`files/content.md` 必填（缺失打开文章返回 `Corrupt`）；`files/snapshot.html` 可选（缺失回退纯净阅读，清洗保留 `<head>`/`<style>`、去脚本）；正文图片引用相对条目目录的 `files/inline/<sha8>.<ext>` 或 `files/cover.<ext>`，尺寸记录在 `inline_images`，封面宽高同时写入条目 `width`/`height`。

## 4. `library.json` 与写事务

- 当前版本 `LIBRARY_SCHEMA_VERSION = 1`；`schema_version > 1` 返回 `Unsupported`。
- 字段：`schema_version`、`revision`（`u64`，缺省 0，每次实际写入提交 `+1`）、`id`（`lib_…`）、`name`、`folders[]`（`id`、`name`、`parent`、`scope`=`gallery`|`clips`、`color`=`#RRGGBB` 或 null、可选 `icon`、可选 `updated_at` 与 `deleted_at`（unix 毫秒），外加未知字段 `extra`）、`clip_tags[]`、`gallery_tags[]`、`tag_styles`（可选映射，`#[serde(default)]` 且空表不落盘）、`pending_folder_cleanup`（可选，`#[serde(default)]` 且空表不落盘，键为被删除文件夹 ID，值为 `{folders:[FolderId], items:[[ItemId, added_at_ms]]}`，记录待清理文件夹子树与受影响条目，旧库缺省为空、向后兼容），未知顶层字段保留在 `extra`。读取时自动修复缺失/自指的 `parent`，写回时保留其它字段。
- **自定义文件夹 / 标签图标（方案 A，v0.1.9 起）**：
  - 图标只存 `{"kind":"line"|"emoji","value":"..."}`，绝不存任意文件路径或 base64。`line` 的 `value` 必须在内置 42 颗线性图标白名单 `LINE_ICON_IDS` 内；`emoji` 必须是单个合法 Emoji（支持 ZWJ 组合、肤色修饰、区域旗帜、标签旗帜与键帽，拒绝 ASCII、多 Emoji 连写与超长输入）。非法图标/颜色读取时降级忽略，写入入口校验拒绝。
  - 文件夹：`folders[].icon` 可选（缺省/`null` 为默认文件夹线性图标）；`folders[].color` 沿用 `#RRGGBB`（缺省/`null` 为默认石板灰）。`folders[].updated_at` 与 `deleted_at` 为同步用时间戳/墓碑字段（`#[serde(default)]`，缺省不落盘）；读取与列表输出跳过 `deleted_at` 非空的墓碑文件夹，旧库缺字段无缝兼容。
  - 标签：`tag_styles` 为以归一化标签名为键的映射，值 `{id?, icon?, color?, updated_at?, deleted_at?}`（全部 `#[serde(default)]`，可选字段缺省不落盘）。`id` 为 `tag_<ULID>`（首次写入样式时生成并保持稳定），`updated_at`/`deleted_at` 为 unix 毫秒；删除标签不再被任何空间引用时写入墓碑（清空 `icon`/`color`、记录 `deleted_at`/`updated_at`）而不是物理删除记录。`item.json` 的 `tags` 仍为字符串数组，存储形态不变；未设置样式的标签保持默认 `#` 与中性灰。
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

## 11. 图库迁移、整库导出与同步清单（v0.1.9 / v0.1.10）

- **共享排除表（`sync_manifest`）**：`PathClass` 分四类——`Truth`（`item.json`、`files/**`、`library.json`、`external-tags.json` 等真相源）、`Derived`（`index.db*`、`cache/**` 等可删重建派生层）、`LocalState`（`staging/**`、回收站/下载锁等本机运行态）、`Secret`（`.fullfold/bridge.json` 等含令牌文件）。`external-tags.json` 虽分类为 `Truth`，但物理位于 `.fullfold/` 下，按排除规则不进入导出包、也不参与云同步。`is_excluded_path` 严格排除 `.fullfold/`（含旧 `.tuxia/`）与 `bridge.json`、`index.db*`、缩略图缓存、下载锁（`.download.lock`）、暂存（`staging/`、`cache/`、`thumbs/`）及系统垃圾/临时文件；`scan_tree` 跳过符号链接并按归一化路径确定性排序，全文件 SHA-256 以 2 MiB 流式缓冲计算（禁止整文件读入）。导出包的 `manifest.json` 与 `checksums.sha256` 复用同一扫描与校验函数。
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

## 13. 云同步本机状态与自部署检查点（v0.1.10）

> 源码真相源：`crates/core/src/sync/{state,snapshot,protocol,engine,conflict,history,video,merge,remote,selfhost,cloudflare_deploy}.rs`、`crates/app/src/state/cloud_sync/config.rs`、`crates/app/src/platform/secrets.rs`、`crates/app/src/bg/cloud_sync_deploy*.rs`；协议跨端真相源：`services/cloud-sync-worker/shared/protocol.json`（与 Rust `protocol.rs` 常量、字段顺序、规范 JSON 一致）。

### 13.1 状态根与 Edition 隔离

- 云同步全部本机状态位于 **`<config_dir>/sync/`**，`<config_dir>` 随 `Edition` 解析（正式版与 `Fullfold Dev` 的配置目录天然隔离，另有各自日志/端口段）；**状态根位于图库目录之外，绝不向图库写入同步状态、连接配置、密钥、检查点或备份**。同步对图库只按合并结果经暂存与原子改名写共享真源（`item.json`、`files/**`、`library.json`），不写 `.fullfold/` 下的同步专有文件。

```text
<config_dir>/sync/
  device.json                                   # 本机稳定设备身份（dev_<26位ULID>）
  libraries/<library_id>/
    state.json                                  # 该图库同步开关、基线、日志、历史与墓碑
    deploy-checkpoint.json                      # Cloudflare 一键部署检查点（非密，按图库隔离）
    connection.json                             # 非密连接配置（S3/WebDAV/自部署）
    conflicts/<id>.json                         # 待处理开放冲突草稿
    conflicts/resolved/<id>.json                # 已解决冲突全文（核对/追溯）
    conflicts/undo/<token>.json                 # 10 秒撤销所需原始字节与副本路径
    backups/first-<created_ms>/**               # 首次开启同步前的本机元数据备份
    cache/baseline.json                         # 基线快照缓存（可删可重建）
    catalog-state.json                          # catalog 发布增量状态（已上传内容地址、上次 manifest etag 与远端指纹）
```

| 路径 | 用途 | 可删性 / 不可删边界 |
|---|---|---|
| `device.json` | 设备身份 `{v:1,id,name,created_ms}`；首次按 `fallback_name` 创建后幂等复用 | **不应手删**：删除后下次同步会生成新设备 ID，被其他设备视为新设备（影响墓碑 `seen_by`、活跃设备与历史设备归属） |
| `libraries/<library_id>/state.json` | `LibrarySyncState`：`sync_enabled`（默认开）、`paused`、`sync_scope`（`{images,clips,videos}`，默认图像开/剪藏开/视频关）、`sync_start`（`not_started`/`deferred`/`started`，仅 `started` 允许上传）、`last_head`、`baseline_commit`/`baseline_tree`、`last_sync_ms`/`last_sync_summary`/`last_error`、`backup_done`、`log`（最多 50 条）、`history`（30 天内）、`tombstones`；未知字段原样保留 | **不应手删**：缺失会回退默认状态，丢失墓碑（可能导致已删条目复活）、历史索引与 `backup_done`，下次同步重建基线并重新执行首次备份检查（已有备份幂等复用） |
| `libraries/<library_id>/conflicts/<id>.json` | 待处理冲突草稿（双方文本、词级差异来源、条目定位） | **不应手删**：属于未处理用户冲突证据；丢失后冲突不可再从本机恢复 |
| `libraries/<library_id>/conflicts/resolved/<id>.json` | 已解决冲突全文 | 用户状态/审计记录，非缓存，不应手删 |
| `libraries/<library_id>/conflicts/undo/<token>.json` | 10 秒撤销记录（含原 `item.json`、`content.md` 字节与 `KeepBoth` 副本路径） | 由解决/撤销流程管理；过期或已用由流程清理，不应手删 |
| `libraries/<library_id>/backups/first-<created_ms>/` | 首次开启同步前备份：全部条目目录的 `item.json`（保持相对路径）、`<meta>/library.json` 与 `manifest.json`（相对路径 → SHA-256/字节数、条目数、总字节、创建时间）；不复制图片、视频、缓存、索引与任何密钥；已完成过则幂等复用现有备份 | **不应手删**（回滚兜底）；不自动清理 |
| `libraries/<library_id>/cache/baseline.json` | 基线快照缓存（v1，含提交/树哈希、资产、条目、库元数据、墓碑与正文） | **可删可重建**：缺失、损坏或哈希不匹配时回退远端按基线提交重建 |
| `libraries/<library_id>/connection.json` | 非密连接配置（v1）：连接 ID、标签、S3 端点/桶/区域/前缀、WebDAV 地址/同步目录或自部署端点 | **不应手删**：断开连接必须由应用先删系统凭据、成功后再删本文件并关闭同步 |
| `libraries/<library_id>/catalog-state.json` | catalog 发布增量状态（v1，非密）：`uploaded_blobs`（已成功上传到 `o/<sha256>` 的预览/分片内容地址集合）、`last_manifest_etag`（仅 manifest 成功后更新）与 `remote_fingerprint`（远端身份指纹，不含密钥；换远端或 `v != 1` 重置增量，远端无 manifest 亦强制重传）；catalog 是派生缓存 | **可删可重建**：删除后下次同步重新上传预览/分片并按 CAS 重发 manifest，主同步不受影响 |
| `libraries/<library_id>/deploy-checkpoint.json` | 自部署检查点（非密，v1，按图库隔离）：账号 ID/展示名、workers.dev 子域、D1 uuid、R2 桶/回落标记、Worker 上传/子域/URL、迁移完成位、`setup_done`、更新时间与未知扩展字段 | 仅在放弃续跑时可忽略/删除；成功后由应用自动删除；损坏或版本不符会被忽略（可重新开始） |

### 13.2 密钥与自部署待保存结果边界

- 密钥只存系统凭据库，**绝不进入图库、`connection.json`、`deploy-checkpoint.json`、日志、错误文案或 `Debug` 输出**：
  - Windows：系统「凭据管理器」（通用凭据，DPAPI 保护）；
  - macOS：系统钥匙串（Keychain `SecItem*`，密钥仅内存字节传入）；
  - Linux / 其它 Unix：`<config_dir>/sync/secret-<hash>.json`，权限收紧 `0600`（文件权限兜底，非系统级密钥链）。
- 凭据账户名为 `fullfold.cloud-sync.<edition>.<library_id>.<connection_id>`，保存 S3/WebDAV/自部署连接密钥（自部署为 `qk_...`）；`Debug` 与错误均为脱敏文案。
- 一键自部署成功但本地连接保存失败时，待保存结果（`worker_url`、`connection_key`、`storage`）写入系统凭据库临时条目 `fullfold.cloud-sync.<edition>.<library_id>.deploy-pending`（仅此处与内存持有明文）；退出或切库保留该临时条目与检查点供续跑，重试只重跑「写系统凭据 → 原子写 `connection.json` → 触发同步」保存事务，不再请求 Cloudflare，避免命中 `already_initialized`。

### 13.3 云端对象、协议版本与分块阈值

- 协议标识 `fullfold-sync/1`，`PROTOCOL_VERSION = 1`、`OBJECT_VERSION = 1`、`COMMIT_FORMAT_VERSION = 1`、`COMMIT_APP = "fullfold/0.1.10"`、`enc = "none"`；跨端冻结契约同时登记在 `services/cloud-sync-worker/shared/protocol.json` 与 `shared/vectors.json`（Rust 测试读取同一向量逐字节对齐）。
- 远端对象键（相对同步 prefix，全部不可变、按内容寻址；仅 `head.json` 可变且只经条件写更新）：
  - Blob `o/<sha256>`：小文件原始字节，哈希等于键；
  - Chunk `c/<sha256>`：大文件分块原始字节（1 B–8 MiB），哈希等于键；
  - FileIndex `i/<整文件 sha256>`：大文件分块清单（规范 JSON，`kind=chunked`，内部 `sha256` 等于键，非尾块 8 MiB、尾块 1–8 MiB、总和等于 `size`）；
  - Tree `t/<sha256>`：目录树规范 JSON（条目 `{path,sha,size,chunked}` 按路径 UTF-8 字节升序严格无重复，`chunked == (size > 32 MiB)`）；
  - Commit `m/<sha256>`：提交规范 JSON（`v,seq,tree,parents,device,device_name,time_ms,message,enc,app,format`）；
  - 头部 `head.json`（`v,seq,commit,head_id,updated_ms,device`），写入须满足 `expected_etag == 当前 head_id` 且 `seq == 当前 seq + 1`；首次创建 `expected_etag = null` 且 `seq = 1`；新提交 `parents` 必须包含当前头提交。
- 规范 JSON 固定为紧凑 UTF-8（`serde_json::to_vec` 字段顺序、无空白、无未知字段），禁止 `HashMap` 顺序进入规范字节；相对路径为非空 POSIX 路径，禁止前导/尾随 `/`、反斜杠、NUL、Windows 盘符与 `.`/`..` 段。
- 分块与限额常量（以 `crates/core/src/sync/protocol.rs` 与 `shared/protocol.json` 为准）：分块阈值 `CHUNK_THRESHOLD_BYTES = 32 MiB`，分块大小 `CHUNK_SIZE_BYTES = 8 MiB`，单文件上限 `MAX_FILE_BYTES = 1 GiB`，单批上传建议上限 32 MiB / 64 个对象；单对象请求体上限 32 MiB。

### 13.4 自有服务端 `/v1/*` 契约（自部署 Worker）

服务端为 Node 24 可直接运行与测试的零运行时依赖 Workers + D1 + Durable Objects（`AccountDO`/`LibraryDO`/`BlobsDO`）+ 可选私有 R2，只做对象信封、哈希与 CAS 校验并原样存储字节，不解析 Fullfold 业务 JSON，不写 `console` 日志、不采集 IP/UA，错误体固定为 `{"error":{"code","message"}}`（限流附带 `error.retry_after_ms` 与 `Retry-After`）。

| 方法与路径 | 鉴权 | 语义 |
|---|---|---|
| `GET /v1/health` | 无 | `200 {ok,service:"fullfold-cloud-sync",protocol:"fullfold-sync/1",storage:"r2"\|"do"}` |
| `POST /v1/setup` | `X-Setup-Token == SETUP_TOKEN` | 仅首次成功：生成账号/库并返回 `qk_` 连接密钥（明文只返回这一次）；之后 `409 already_initialized`；错令牌 `403 forbidden`，未配置 `503 setup_disabled` |
| `POST /v1/pairing-codes` | `Bearer qk_...` | 生成一次性 `qp_` 配对码（24 随机字节），`201 {code,expires_at_ms}`；TTL 10 分钟、单次使用、每账号最多 8 个活跃码，超限 `429 too_many_pairing_codes`（带 `Retry-After`）；服务端只存哈希 |
| `POST /v1/pair` | 无 | 提交 `{"code":"qp_..."}`，原子校验并消费后返回当前 `qk_` 明文；过期 `401 pair_expired`、已用/未知/格式错 `401 pair_invalid`、服务端无法派生 `503 pair_unavailable`（不消耗配对码）；并发消费同一码仅一个成功 |
| `GET /v1/head` | `Bearer qk_...` | `200 {head,etag}`；尚未建头 `404 no_head` |
| `PUT /v1/head` | `Bearer qk_...` | 条件写 CAS（`If-Match` 优先于 body 的 `expected_etag`；两者都缺按冲突处理）；成功 `200 {etag}`；`409 conflict`（顶层附当前 `current`）、`409 invalid_parent`、`422 invalid_head`；`LibraryDO` 串行事务内校验 `m/` 与 `t/` 存在且信封合法、`commit.seq == head.seq`，原子更新头并追加提交日志 |
| `HEAD/GET/PUT/DELETE /v1/objects/{kind}/{sha256}` | `Bearer qk_...` | `kind ∈ o,c,i,t,m` 且 sha 为 64 位小写十六进制；`PUT` 首次 `201`、幂等 `200`，校验信封并记配额（超限 `507 quota_exceeded`，超 32 MiB `413 too_large`，非法 `422 invalid_object`）；`GET` 原始字节；`HEAD` 返回长度与 ETag；`DELETE` 幂等并释放配额；无对象列举或 GC 端点 |

- `qk_` 由 `HKDF-SHA256(SETUP_TOKEN, salt="fullfold-sync/qk-derive/v1", info=account_id)` 派生 32 字节，服务端只持久化 `SHA-256(qk_)` 与配对码哈希。`SETUP_TOKEN` 须为 ≥32 字节随机值且部署期间保持稳定：**轮换或删除后，新 `/v1/pair` 返回 `503 pair_unavailable` 且不消耗配对码，但既有 `qk_` 仍按存储哈希校验有效；初始 `/v1/setup` 不可重复（`409 already_initialized`），重新初始化不可能**。
- 存储模式：绑定 `R2_BUCKET` 时使用 R2（键 `accounts/{account_id}/objects/{prefix}/{sha256}`），否则回落 `BlobsDO`（512 KiB 分片，键 `{prefix}/{sha256}`）；默认配额 DO 4 GiB / R2 9 GiB（可由 `QUOTA_DO_BYTES` / `QUOTA_R2_BYTES` 覆盖），按账号下不同对象键去重记账、幂等重传不重复计费、删除释放。D1 仅作最终一致的目录投影（写失败忽略），同步正确性、配额与 CAS 不依赖 D1。

### 13.5 同步、合并、冲突、历史与备份不变量

- **同步范围**：只同步 `sync_manifest::is_excluded_path` 之外的 Truth 文件；`.fullfold/`（含旧 `.tuxia/`）、`index.db*`、缓存/缩略图、暂存、下载锁、`bridge.json` 与系统垃圾一律排除。因此 **`<meta>/external-tags.json` 不进入云同步**。`item.json` 脱敏为共享文档（按第 3 节字段归属剥离设备本地 `source_path`/`quiet_doc`/`video_file`/`videos[].file` 与派生 `palette`/`palette_version`）；`library.json` 规范化为虚拟路径 `meta/library.json`（移除本机 `revision` 与 `pending_folder_cleanup`）；墓碑写入 `meta/tombstones.json`。
- **开关与暂停**：`sync_enabled=false` 或 `paused=true` 时零远端请求（分别返回 `Disabled` / `Paused`）；取消（切库/退出/断开）视为 `Cancelled`，不写入 `last_error`、不触发退避。
- **首次备份**：首次执行同步（`backup_done=false`）前先创建 `backups/first-<created_ms>/` 本机元数据备份，失败则中止本次同步且不标记完成；备份幂等，不复制原件、缓存、索引或密钥。备份先在隐藏临时目录组装，全部条目与 `manifest.json` 写完后整体原子改名发布；逐文件读写与目录改名对 Windows 瞬态占用/拒绝访问（`ERROR_ACCESS_DENIED`/`ERROR_SHARING_VIOLATION`/`ERROR_LOCK_VIOLATION`）做有界退避重试，非瞬态错误立即失败并清理临时目录。
- **头部 CAS 与重试**：`put_head` 冲突时重读远端并重新合并，单次 `sync_once` 最多 `MAX_HEAD_CAS_ATTEMPTS = 5` 次，耗尽返回 `SyncError::Conflict`；不支持条件写的后端必须写后回读校验，绝不静默覆盖其他设备的更新。
- **三方合并与冲突草稿**：以「本机为 ours、远端为 theirs、上次基线为 base」自动合并资产、条目/字段、正文块、库元数据与墓碑；只有离线分叉超过 `CONFLICT_OFFLINE_GAP_MS`（5 分钟）且双方相对基线各改动至少 `CONFLICT_MIN_CHANGED_BLOCKS`（3 个正文块）才生成冲突草稿，其余走自动合并（单边改动取改方、删改相遇改方胜、双方同改按 `updated_at` 较新者胜，文件夹/标签按 `updated_at` 优先逐项合并、标签样式同时间墓碑优先）。
- **冲突解决与 10 秒撤销**：冲突记录、已解决记录与撤销记录全部在库外 `conflicts/`。解决三选一：`KeepLocal`（保留本机正文，只推进时间戳与 `rev`）、`UseTheirs`（原子写回对端正文并更新 Markdown 主文件 `sha256`/`bytes`）、`KeepBoth`（本机留在 `content.md`，对端写入 `files/content (2).md` 等不覆盖副本）；解决只写本地与库外状态、不联网，下次同步自动推送收敛。撤销窗口 `UNDO_WINDOW_MS = 10_000`，成功撤销恢复原 `item.json`/`content.md`、删除 `KeepBoth` 副本并令冲突重新开放；过期、未知或已用令牌返回 `Ok(false)`，过期记录顺带清理。
- **版本历史与恢复**：沿远端提交父链回溯（设扫描上限防环），返回近 `VERSION_HISTORY_RETENTION_DAYS = 30` 天内最多 200 条（当前头提交始终包含并标记），本地 `state.history` 也按 30 天裁剪；`version_article_preview` 只读不写盘、不改状态。恢复到旧版本会先校验提交/树对象，再以当前头为父经 CAS 写**新提交**并把目标树按同步规则落盘，旧提交与历史全部保留，不重写远端历史。
- **同步范围与显式开始门**：`state.sync_scope` 控制图像/剪藏/视频原文件；`state.sync_start` 非 `started` 时引擎/后台零上传（新连接保存后为 `not_started`，「稍后设置」为 `deferred` 且重启不自动传）。未选分类不进本地快照/上传树、不下载落盘，远端已有内容保留且不产生墓碑；旧 `state.sync_videos` 升级时迁移为 `sync_scope.videos` 并视为 `started`。容量经 `SyncEngine::capacity` 返回本地分类统计、预计上传与云端已用（未知为 `None`）。
- **同步视频（`sync_scope.videos`）**：默认关闭。关闭时本机视频原件（`video_file` / `videos[].file` 引用及 `files/videos/`、`files/original.<视频扩展名>`）不进入本机快照、不上传也不下载落盘，落盘阶段保护本机已有视频不被删除；封面、元数据、正文与实况伴生视频（`files/live.*`）仍同步。开启后视频原件随快照同步。恢复历史版本遵循同一规则。
- **删除墓碑**：条目永久删除登记 `ItemTombstone{id,purged_at_ms,device,seen_by[]}`，跨端合并取最大删除时间、合并去重 `seen_by`；仅当距删除时间满 `TOMBSTONE_RETENTION_DAYS = 30` 天且全部活跃设备（本机、当前头提交设备、历史索引设备、墓碑设备与 `seen_by`）都已见过时才清理；存活条目取消同名墓碑，对端修改过的条目胜出并撤销墓碑。
- **基线缓存降级**：`cache/baseline.json` 缺失/损坏/不匹配时从远端基线提交重建；仅基线对象确实缺失或内容损坏才降级为无基线合并，瞬时远端或本地 IO 错误必须透传，避免把已删条目误判为首次合并而复活。远端头部前进时，未变更的条目 `item.json` 与 `files/content.md` 可按同路径、同 `sha256`/字节数与基线复用（复用前复核内容哈希，未命中或缓存不可用则从远端回读），合成树哈希仍必须与远端树一致；远端被引用对象缺失仍返回缺失错误。
- **本机状态脱敏与文案**：`SyncError`、`RemoteError`、`DeployError` 与各类 `Debug` 输出均不含密钥/令牌/认证头；面向用户文案按 S3、WebDAV、自部署后端分别映射（重试判定见 `docs/CORE-API.md`）。
