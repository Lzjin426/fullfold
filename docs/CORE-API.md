# Fullfold 核心库接口契约

界面层只依赖 `fullfold_core::Backend` trait 与 `crates/core/src/api.rs` 的公开类型；
`crates/core` 不得依赖 GPUI 或任何界面代码。**类型与方法的唯一真相源是源码**，完整签名用
`cargo doc -p fullfold-core --no-deps --open` 查看；本文件只约定跨层契约与不变量。

## 接口边界

- 界面层 → 核心库：只经 `Backend` trait（`crates/core/src/api.rs`）；临时假后端在 `crates/app/src/fake.rs`。
- AI 对话归档：`CaptureArticle.chat: Option<ChatArchive>`（`crates/core/src/chat.rs`）随文章载荷保存到 `item.json.chat`；`Backend::item_chat(&ItemId)` 读取结构化归档（默认实现返回 `None`，`Fullfold` 返回真实归档）。`scope=whole` 同规范化对话 URL 原地续存，旧轮次原样保留并重锚高亮，不产生重复条目；流式半截回答在续存时按前缀规则补全，x.com Grok 会话 URL 保留会话 ID。
- 核心库 → 磁盘：图库目录即真相源（`item.json` + 原始文件）；`.fullfold/index.db`、`cache/thumbs/` 可删重建。
- 浏览器扩展 → 桌面端：只经本地桥；协议常量在 `crates/bridge/src/lib.rs`，载荷限额由 `scripts/payload_limits.py` 统一校验。
- 云同步（v0.1.10）：核心同步模块 `fullfold_core::sync` 不挂在 `Backend` trait 上，由桌面端后台执行器 `crates/app/src/bg/cloud_sync*` 直接调用并在库外状态目录读写；界面层只派发 `bg` 任务并接收 `Msg` 快照，不直接构造远端、不读密钥、不碰同步状态文件。

## 硬性不变量

- 桌面清空回收站先经 `Backend::trash_snapshot` 取整库清单，按 ID 去重。后台绑定库 ID、根目录和请求号。`purge_confirmed` 在写锁内复核 ID、类型与删除时间，清单变化返回 `None` 并要求再次确认。部分失败只按实际删除的 ID 裁剪撤销记录。
- 磁盘空间（设置「磁盘空间」方案 A）：`Backend::disk_space_report` 只读返回 `DiskSpaceReport`（剪藏离线视频 / 网页快照与配图 / 本地图片 / 外部图库与 iCloud 临时缓存 / 冗余与残留缓存 / 主图库缩略图 / 资料库记录七类；回收站独立返回 `trash_count`/`trash_bytes` 且不计入 `total_bytes`；扫描触及 `STORAGE_USAGE_MAX_ENTRIES` 预算置 `truncated=true`）。`safe_clean` 只清理未占用、可重建的 `cache/apple-photos/{thumbs,previews,videos}`、`cache/video-thumbs`、确认废弃的 `cache/apple-photos/live` 与非活动下载工作区/`.part`/`.ytdl`/旧 `.video-dl*` 残片，跳过活跃 `owner.lock` 租约与占用中的临时文件；绝不调用整删主图库 `cache/thumbs` 的 `clear_cache`。`release_offline_videos` 按锁定目标列表逐项复核并复用单条视频删除，只允许网页剪藏下载的离线视频，严格排除受保护项（`VideoProtection`：本地导入唯一原片 `LocalOriginal`、实况伴生视频 `LiveCompanion`、共享引用 `SharedReference`、来源不明 `UnknownOrigin`）；`DiskSpaceReport.offline_videos` 给出弹窗所需的条目/视频元数据、大小、时长、封面与保护类别，`offline_video_bytes()` 汇总当前总占用；真实实况照片（`kind=image`、无 `videos[]`）由扫描补扫 `live_photo_video` 并固定 `video_id = "live"` 纳入列表与保护统计，不参与释放目标解析。删除只清本地视频文件并把 `videos[].file` 置空、本地 `bytes` 归零，保留条目、封面、正文、高亮、笔记与原链接，并保留 `videos[].content_sha256` / `content_bytes` 内容身份（下载完成时写入完整 SHA-256 与字节数，旧库缺省按 `None` 兼容；旧无 `videos[]` 单槽视频在 `effective_videos` 以 `item.sha256` / `item.bytes` 为身份，释放时固化到 `videos[0]` 再清本地字节）；旧单条 `delete_video_file` 同样复用 `video_release_exclusion` 保护本地原片、实况伴生与共享引用。结果以 `released_bytes/released_count/skipped_ineligible/failed` 与逐项 `released_targets` 回报。

- 图库迁移与整库导出（`crates/core/src/{folder_import,eagle_migration,library_export,sync_manifest}.rs`，经 `Backend` 默认方法暴露，wasm 后端返回 `Unsupported`）：`scan_folder_import`/`scan_eagle_import` 只读预检文件数、体积、重复预估与目标磁盘空间；`import_folder_tree`/`import_eagle_library` 流式复制 + SHA-256 去重 + 幂等文件夹还原，源目录与 `.library` 严格只读，取消保留已完成项；`scan_library_export`/`export_library` 无锁定只读生成 `library/` + 可选 `markdown/` + `manifest.json`（`fullfold-export/1`、`export_complete:true`）+ `checksums.sha256` + `README.md` + 可选 ZIP，绝不含 `.fullfold/`、`bridge.json`、索引/缓存/暂存，默认剔除本机绝对 `source_path`/`quiet_doc`。`sync_manifest` 提供 `PathClass` 四类分类、确定性排序、2 MiB 流式 SHA-256 与共享排除表，供导出与 v0.1.10 云同步复用；`ItemJson` 新增可选 RFC3339 UTC `updated_at` 与 `rev: u64`（缺省 0），所有写入口统一经 `write_item_json` touch 递增。
- 所有方法阻塞；界面层负责放到后台线程，渲染线程不得直接 `import` 或 `thumbnail`。
- 写盘一律「临时文件 → fsync → 原子改名」。条目、元数据和索引维护共用 `index.db-library.lock`。写路径依次取得实例写锁、图库锁、已有的旧 `library.lock`，随后才访问内存元数据和索引。公开进度回调在释放写锁后调用。视频租约与下载工作目录位于 `cache/video-downloads/<条目 ID>/<token>/`（`owner.lock` 以 OS 独占锁判活；条目 `files/.download.lock` 仅作关闭状态 token 哨兵），维护打开可回收进程退出后释放的租约。发布前持锁复验条目位置、未入回收站、来源与 token。跨目录改名受限时，在写锁外准备目标目录 `.part` 副本，再持锁复验后同目录原子替换。移入和恢复回收站先移动目录，成功后提交条目删除状态；元数据写入失败时搬回/回滚，回滚失败保留 dirty 供下次重扫。
- `Fullfold::open_read_only` 打开已有图库，不创建任何目录或锁文件、不写盘，跳过条目迁移、暂存回收、文件夹清理续作与视频下载回收。查询仅复用版本当前、非 dirty 且条目证据已验证（`max_item_schema_version` 与 `item_schema_files` 文件戳）的磁盘索引，必要时在内存重建索引。`Fullfold::open` 和 `open_named` 支持写入和维护（获取统一图库锁、续作清理与回收），`open_named` 的名称仅用于初始化。
- `library.json` 的修改从磁盘最新版本重放，冲突由 `CoreError::Locked` 报告。旧文件的 `revision` 缺省为 0，每次实际提交递增。文件夹删除同时把子树与受影响条目登记到 `pending_folder_cleanup`。重试或维护打开可清理其余条目，暂不可读写的条目保留待办且不阻断打开，原条目目录已删除时清理残留索引。
- 缩略图 `px` 只接受 256 / 512 / 1024，其它值就近取整；同一张图并发请求需串行化。
- 图片按 SHA-256 去重，重复导入只计入 duplicates；导入/捕获失败不中断整批。
- SVG/TIFF/BMP/ICO 入库保留原文件（数据真相源），另生成 `files/render.png` 派生图；缩略图与灯箱优先用派生图（`preview_path`），复制/导出/外部打开始终用 `original_path`。AVIF/HEIC 本地导入返回 `Unsupported`（“AVIF/HEIC 暂不支持，请转为 PNG/JPG 导入”）。
- 错误统一 `CoreError`：`NotFound` / `Io` / `Unsupported` / `Corrupt` / `Locked`，界面只按这五类提示。
- 图片和文章写 `schema_version = 1`，视频剪藏写 `schema_version = 2`。校验依据仅记录已读成功的条目（`item_schema_files` 文件戳与 `max_item_schema_version`）；条目暂不可读时仍可打开，后续维护打开会重试并保留 `item_schema_scan_incomplete` 未验证信号。标记缺失或异常、文件集合或时间戳变动时重新扫描，以实际条目判定兼容性（陈旧过高标记不直接拒开，实际存在更高版本条目才 `Unsupported`）。只读打开需要重建时使用内存索引。外部绕过 Fullfold 修改文件时，若路径、大小和相关时间戳均保留，需显式扫描才能保证发现。
- 正文图片尺寸：凡落盘并进入正文映射的图片（含封面）都必须写入 `inline_images` 的真实宽高；阅读器只按该表预留版位。普通 PNG 封面与正文共用既有内容校验命名 `files/inline/<sha8>.png`（`item.cover` 指向同一文件，不重复保存字节）；派生格式封面仍保留 `files/cover.<ext>` 原件与 `files/cover.png` 预览。旧库布局零迁移。
- 视频剪藏：`kind = "video"` 归入剪藏空间（`ScopeFilter::Clips` 同时含文章与视频；`Gallery` 仍只含图片；`None` 三种都含）。真相源是 `item.json` 的 `videos[]`（`ItemVideo`，`schema_version = 2` 不变）：每条视频自带 `page_url` / `media_url` / `platform` / 专属封面 `files/videos/<vid>.<ext>` 与播放文件 `files/videos/<vid>.mp4`；视频封面与 `item.cover` 彻底解耦（文章没有配图封面时才复制一份到 `files/cover.*` 供列表卡片）。没有 `videos` 的旧条目由 `Item::effective_videos` 自动合成 `v0`，沿用 `files/original.mp4` 兼容槽，零迁移；旧单槽视频内容身份回退 `item.sha256` / `item.bytes`。秒存只写封面与元数据，绝不触发视频下载；按需下载由阅读器/视频卡片的「离线下载」触发，`download_video_at`（`video/mod.rs::download_item_video` 为无界面入口）完成时写入完整文件 `sha256` 与字节数到 `ItemVideo.content_sha256` / `content_bytes`。设置 `video_auto_download_on_clip`（默认 `false`，持久化于 `settings.json`）是唯一「剪藏时自动离线下载」开关：开启后除桥接入库 `auto_download` 外，`save_capture`（含 `/v1/capture` 携带 `videos[]` 的文章/视频剪藏）完成通知会携带新落库条目的未就绪视频槽位，主线程对每个未就绪且未在下载的槽位调用 `start_video_download_at(..., force=false, auto_play=false)`，复用任务卡、引擎缺失提示、待下载与去重机制；关闭时保持只秒存不下载。下载在 `crates/core/src/video/`：直链优先（无后缀也认，失败回退 `page_url` 给单进程 yt-dlp）、最多一次编码探测、能直放不转码；引擎固定版本与 SHA-256 内嵌在 `video/manifest.rs`。合规：手动单条、不追更、DRM/VIP 明确拒绝、失败退避重试。
- 视频登录态：桥侧 `POST /v1/video/session-cookies` 同时接受结构化 `cookies[]`（首选，≤128 条、请求体 ≤64 KiB）与旧 `cookie_header`；会话只在内存、按平台 30 分钟过期。交给 yt-dlp 时写 `0600` 临时 Netscape `cookies.txt`（`--cookies`，禁止 `--add-header Cookie:`），守卫 `Drop` 零覆写并删除，创建时清理 2 小时以上孤儿文件；直链 HTTP 下载按每跳 URL 的 host/path/HTTPS 重新筛选 Cookie，绝不跨域泄露。
- Quiet 双向同步：文章条目可带可选字段 `quiet_doc`（`library` / `library_path` / `path` / `last_rev` / `last_synced_at` / `synced_note_ids` / `pending`），不提升条目 schema 版本，旧库无该字段直接兼容。版本快照写在条目目录 `versions/`（首行 HTML 注释存 rev/时间/doc，正文为 Quiet 当前 Markdown + 批注清单），每个条目最多保留 30 份且总量不超过 64 MB；待推队列最多 500 条。相关接口：`quiet_link` / `quiet_unlink` / `quiet_linked` / `quiet_note_result` / `quiet_save_version` / `quiet_versions` / `quiet_version_read`。
- 图库评分与出处：`item.json` 可选字段 `rating`（0 未评分不落盘，1..=5 对应星级；>5 拒绝）与 `sources[]`（`ItemSourceRef`，空表不落盘，记录正文配图多出处）；`Patch.rating` 仅更新评分，`Filter.rating` 支持 `Unrated` / `AtLeast(n)`。派生 SQLite 索引 schema 为 14（含 `items.rating` / `items.published_at` / `items.palette_version`、`item_colors` 的 OKLab 分类列、`item_sources`（主键含 `library_id`，复制库同 ID 来源不互相覆盖）、`clip_image_rows` 与 `clip_article_cache` 派生槽位/缓存，全部可删重建；旧版本索引打开自动重建）；剪藏配图目录经 `clip_images_page` 按偏移分页、`clip_images_backfill_step` 有界增量补齐槽位、`clip_images_retry_unreadable_step` 有界重试失败文章（按 `added_at DESC, id ASC` 键集游标轮转；`clip_images_page` 默认或 `clip_images_page_with_reset(..., reset_unreadable_retry_cursor=true)` 显式刷新第一页及换库时重置游标，自动增量刷新第一页传 `false` 保留轮转进度，避免永久失败项饿死后续），旧版无出处图片仅按来源网址与文件名标为 `gallery_unconfirmed`，显式加入时以原件 SHA-256 核验真实内容去重并回写出处。`article_image_statuses` 仅在活跃同图条目已记录当前库、当前文章、当前目标出处时返回 `InGallery`；同图存在但本库出处缺失（含恢复后补出处写入失败）返回 `InGalleryUnlinked`（只读探测不写库，需显式采纳补记）。`restore_adopted_image` 校验真实原件一致后恢复并幂等补齐当前库出处（补记失败时恢复结果保留、可重试补记）；`set_rating_reported` 逐项写评分并回报失败回读值。写回时 `ItemJson.extra` 原样保留未知同级字段，评分、出处、媒体标注互不覆盖。
- 主色元数据与色板筛选：`item.json` 的 `palette` 改由 OKLab 聚类产出（最多 8 个 `#RRGGBB`，纯白 / 近白、纯黑 / 近黑与低饱和灰底归无彩色，不参与有彩色聚类；白底图上的小面积有彩色受更高主导占比门槛约束），`palette_version` 记录算法版本（缺省 0 为旧版）。`item_colors` 为派生索引表：`kind`（1 有彩色 / 0 无彩色）、`family`（9 个 OKLCH 色系）与 `l`（OKLab L×1000）；`Filter.colors` 中每个色号由 `fullfold_core::color` 统一分类：有彩色只匹配同色系且有彩色条目，白 / 灰 / 黑按 OKLab 明度容差只匹配无彩色条目，两类互不误命中。旧版本条目由 `backfill_palette_step(limit)` 后台静默分批重算（读取原图 / 渲染图 / 封面，写回 `palette` 与 `palette_version` 并更新 `item_colors`；批大小有界，失败或原件缺失也标记版本避免死循环）。内存演示后端复用 `fullfold_core::color::palette_matches_query` 保持语义一致。`clear_cache()` 只删除 `.fullfold/cache` 下可重建的缩略图 / Apple 预览 / 视频封面目录，失败时返回 `CoreError` 而不是静默成功。
- 媒体标注：`item.json` 可选字段 `image_notes[]` / `video_notes[]`（`ImageNote` / `VideoNote`，缺省按空表读取、空表省略写入，不提升条目 schema 版本）。图片标注的 `x` / `y` 是相对原图显示矩形的归一化比例（限制在 `0.01..=0.99`）；视频笔记按 `video_id`（空值归 `v0`）与 `at_ms` 定位并稳定排序。`Patch.image_notes` / `Patch.video_notes` 仅整体替换对应字段（`None` 不改）。读取历史 `item.json` 与任何无关 Patch 都原样保留超限记录（不截断、不改写、不丢弃），因此读取不会套用规范化上限；800 字与每类 200 条上限只校验新增或修改后的输入：变更记录去首尾空白并拒绝空文本/超 800 字，新增时若最终条数超过 200 直接拒绝且绝不截断旧记录，历史超限列表允许纯删除清理、编辑已有记录保留其余全部记录并补齐/去重新 ID。保存/删除/撤销恢复在后端绑定资料库代次与目标，读取最新权威条目只改所属媒体字段；写盘只更新 `item.json` 与派生索引，不改原件/视频文件；未知同级字段（如其它版本的 `rating` 或出处）重写时原样保留；标注文字进入全文搜索索引且删除索引后可重建。
- 正文搜索副表（P2）：`items_fts_body`（FTS5 trigram，只收文章正文）+ `body_rows`（item_id → FTS rowid 映射，按 id 删除走 rowid 避免全表扫描）。老 `items_fts` 不动、不提升 schema 版本；旧库打开后由 `backfill_body_step` 后台分批回填（每批 ≤limit，游标 `body_backfill_cursor` 落库，进程退出天然续跑，游标到尾写 `body_backfill_done`）。回填期间旧搜索照常可用，正文组逐步补齐；重建索引（rescan）清空副表并重置游标/完成标记。`search_groups(text, scope, per_group)` 仅供全局搜索面板：标题组=标题/备注/文件名/链接/作者/标签命中（文章的摘要属于正文，不算元数据；视频/图片的摘要仍算），正文组=3 字以上词在正文命中且元数据未全命中，`snippet` 用 `\u{1}`…`\u{2}` 标记命中词、按 bm25 排序；2 字正文命中不进正文组（保持 P1 就地查询语义）。

- 回收站/恢复批量操作：`Backend::trash_outcome` / `restore_outcome` 返回逐项 `ItemOpOutcome { succeeded, failed, error }`；部分失败保留已完成项，`trash` / `restore` 仍以首个错误返回。界面只按逐项回包驱动成功提示与撤销栈。
- 重抓与并发身份：前台确认/提交携带图库身份、请求号与条目版本指纹；后台落盘前复核仍在同一图库且条目版本未变。重抓提交使用完整 staging + journal 原子切换（详见 `FORMAT.md` 第 12 节），索引在提交后重建。
- 捕获载荷与视频：`AttachedVideoPayload` / `ItemVideo` 可带稳定 `source_key`；视频秒存/桥接请求只有在落盘完成后才返回成功，失败不伪装成功。本地视频/实况导入的伴生视频超过 `MAX_LIVE_VIDEO_BYTES`、缺失或落盘失败时，静态主图仍可保存，但 `ImportReport.failed` 明确记录部分失败，且条目保持 `is_live_photo=false` / 无 `live_photo_video`，不把半成品标为完整实况。
- 桥视频任务身份：`VideoBridgeIntake` 绑定入队时图库身份（库 ID + 根目录的稳定 stamp）；后台落盘前核对当前图库一致，切库后的旧请求拒绝并回错误，不写入新图库。

## 云同步模块契约（v0.1.10，`fullfold_core::sync`）

> 导出面以 `crates/core/src/sync/mod.rs` 为准；格式、状态文件与不变量详见 `docs/FORMAT.md` 第 13 节，跨端协议真相源为 `services/cloud-sync-worker/shared/protocol.json` 与 `shared/vectors.json`。

- **分层与编译边界**：`crates/core/src/sync/**` 只依赖核心库自身与纯 Rust/第三方库，**零 GPUI/界面依赖**；仅在原生目标编译（`target_family = "wasm"` 不编译）。同步接口是阻塞式（远端 I/O 同步执行），桌面端必须在 `bg/` 后台线程调用，渲染线程不得阻塞；界面状态只管 `CloudSyncState` 与消息回执。
- **远端抽象与配置**：`SyncRemote`（`test_connection` / `get_head` / `put_head` 条件写 / `object_exists` / `get_object` / `put_object` / `delete_object` / `is_cancelled`）、`HeadRef`、`SyncBackend::{S3,WebDav,SelfHosted}`、`RemoteError`/`RemoteErrorKind`、`MemoryRemote`（测试/演练）。具体后端与配置类型：`S3Config`/`S3Remote`（SigV4、条件写、错误人话分类）、`WebDavConfig`/`WebDavRemote`（Basic 认证、限频、条件写与同源重定向保护）、`SelfHostConfig`/`SelfHostedRemote`（Bearer `qk_`，回环直连、非回环强制 HTTPS 且禁自动重定向）；没有单独的泛用 `SyncConfig` 类型。自部署辅助入口：`selfhost_health` / `selfhost_setup` / `selfhost_setup_with_code` / `selfhost_pair` / `classify_selfhost_error` 及 `HealthInfo`、`PairingCode`、`SelfHostSetupFailure`、`SELFHOST_PROTOCOL`。
- **引擎**：`SyncEngine::open(root, config_dir, device_name)` 只读 `<meta>/library.json` 取 `library.id`、在 `<config_dir>/sync/` 创建/复用设备身份；`set_options(sync_enabled, paused, sync_videos)`、`sync_once(remote, now_ms) -> SyncOutcome`（状态含 `UpToDate`/`Uploaded`/`Downloaded`/`Merged`/`Restored`/`Disabled`/`Paused`，含对象/字节计数、冲突草稿与摘要）、`remote_head`（轻量只读探测，不扫全库）、`load_state`。关闭或暂停时零远端请求；首次同步前先做库外轻量元数据备份；头部 CAS 冲突时重读并重合并，最多 `MAX_HEAD_CAS_ATTEMPTS = 5` 次。`SyncPaths`/`LibrarySyncState`/`DeviceIdentity`/`SyncLogEntry`/`HistoryEntry`/`SyncError` 与首次备份入口 `create_first_backup` 由核心层导出（基线缓存读写为 `sync` 模块内部实现）。
- **冲突与撤销**：`SyncEngine::{list_conflicts, read_conflict, resolve_conflict, undo_conflict_resolution}`；类型 `ConflictChoice::{KeepLocal, UseTheirs, KeepBoth}`、`ConflictDetail`（含词级差异 `WordDiffSegment`）、`ConflictResolution`（`undo_token`、`undo_expires_ms`、`duplicate_path`）、`VersionEntry`、`UNDO_WINDOW_MS = 10_000`。解决只写本地与库外 `conflicts/`，不联网；下次同步自动推送收敛；撤销恢复原文件并重新开放冲突，过期/未知/已用令牌返回 `Ok(false)`。
- **版本历史**：`SyncEngine::{version_history, version_article_preview, restore_version}` 与 `VersionPreview`；历史沿远端提交父链回溯，保留近 30 天最多 200 条且当前头始终在内；预览只读不落盘；恢复以当前头为父经 CAS 写新提交并落盘目标树，旧提交历史保留（状态 `Restored`）。
- **Cloudflare 一键自部署**：入口 `cloudflare_deploy(config, options, control, on_progress)` 与可续跑 `cloudflare_deploy_resumable(...) -> Result<DeployOutcome, DeployFailure>`，辅以 `embedded_worker_modules`（内嵌 `services/cloud-sync-worker/src/*.js` 与 `shared/protocol.json`，上传打包时把协议 JSON 内联进 `src/constants.js` 并跳过独立 JSON 模块）、`generate_setup_token`、`CloudflareAccount`、`CloudflareDeployConfig`、`DeployOptions`、`DeployStep`、`DeployCheckpoint`（仅公开资源标识、非密、未知字段原样保留）、`DeployProgress`、`DeployOutcome`（检查点、`worker_url`、`connection_key`、`storage`；`Debug` 脱敏）、`DeployFailure`（错误 + 最新检查点）、`DeployControl`（协作式暂停、取消与暂停确认，仅在安全边界生效）、`DeployError`/`DeployErrorKind` 及默认常量（Worker/D1/R2 名、配额、兼容日期、就绪超时）。API 令牌、`SETUP_TOKEN` 与 `qk_` 不进入检查点、错误文案、`Debug` 或进度日志。
- **状态与密钥边界**：全部本机状态与连接配置在 `<config_dir>/sync/`（库外、按 `Edition` 隔离），密钥只经系统凭据库（Windows 凭据管理器 / macOS 钥匙串 / Linux `0600` 文件兜底），不得进入图库、`connection.json`、检查点、日志或错误；同步写入图库只经暂存与原子改名写共享真源。库外文件的可删边界见 `FORMAT.md` 第 13 节。
- **错误分类与可重试语义**：`SyncError` 分为 `Io` / `Json` / `Core` / `Remote` / `Protocol` / `Locked` / `TooLarge` / `Invalid` / `Conflict`，`human_message()` 给出不含密钥的中文文案；`retryable()` 仅透传远端错误判定。`RemoteErrorKind` 中可原样重试的为 `Network`、`RateLimited`（带 `retry_after`）、`Conflict`（重读头部后重试）与 5xx `Server`；`Auth`/`BucketNotFound`/`Permission`/`QuotaExceeded`/4xx `Server`/`Protocol`/`Io`/`Config`/`ClockSkew`/`Cancelled` 不可重试；`human_message_for(backend)` 按 S3/WebDAV/自部署给出后端专属文案。`DeployError::retryable()` 对 `Network`、`Paused`、3xx/408/429/5xx `Api` 为真，`TokenInvalid`/`Cancelled`/`Protocol`/`InvalidConfig` 为假。`Cancelled` 不写 `last_error`、不触发退避。
- **跨端对齐**：核心 `protocol.rs` 常量与 `services/cloud-sync-worker/shared/protocol.json` 一致，`crates/core/tests/sync_vectors.rs` 直接读取 `shared/vectors.json` 校验协议向量；Worker 测试以 Node 24 零依赖运行。

## 源码导航

| 需求 | 位置 |
|---|---|
| 类型与 `Backend` 签名 | `crates/core/src/api.rs` |
| 导入、检索、回收站与缩略图实现 | `crates/core/src/backend.rs` |
| 统一图库锁写事务与文件夹清理续作 | `crates/core/src/library_txn.rs`、`crates/core/src/backend.rs` |
| 暂存租约、视频下载租约与回收站一致性 | `crates/core/src/staging.rs`、`crates/core/src/video/mod.rs`、`crates/core/src/backend.rs` |
| 磁盘空间只读扫描、安全清理与离线视频释放 | `crates/core/src/disk_space.rs`、`crates/core/src/video/mod.rs` |
| 浏览器捕获载荷与入库 | `crates/core/src/capture.rs`、`crates/bridge/src/lib.rs` |
| 离线快照清洗 | `crates/core/src/snapshot.rs` |
| 文件夹/Eagle 迁入、整库导出与同步清单 | `crates/core/src/{folder_import,eagle_migration,library_export,sync_manifest,zip_store}.rs`、`crates/core/src/backend/{migration,export}.rs` |
| 云同步协议、引擎、冲突/历史、远端与一键自部署 | `crates/core/src/sync/`、`services/cloud-sync-worker/shared/protocol.json` |
| 云同步后台执行、连接配置/凭据与界面状态 | `crates/app/src/bg/cloud_sync*.rs`、`crates/app/src/state/cloud_sync/**`、`crates/app/src/platform/secrets.rs` |
| 云同步设置页、阅读器冲突卡与版本历史弹窗 | `crates/app/src/ui/settings/cloud_sync/**`、`crates/app/src/ui/reader/cloud_conflict*.rs`、`crates/app/src/ui/cloud_history.rs` |
| 自部署云同步 Worker | `services/cloud-sync-worker/src/*.js`、`services/cloud-sync-worker/shared/` |
| 索引与 FTS | `crates/core/src/index.rs` |
| CLI 与 AI 指南 | `crates/cli/src/`、`skills/fullfold/references/guide.md` |
| 载荷限额与文档同步 | `scripts/payload_limits.py` |

改动跨层类型时同步 `crates/app/src/fake.rs` 与 `crates/core/tests/`；行为变更需补集成测试。
