# Android 客户端本地缓存/索引骨架（L0 / L1 / L2）

本文件说明 `data/cache/` 下的无云缓存分层骨架：演示数据驱动、纯 Kotlin 可 JVM 单测、落盘 app 私有目录；M3 接入真实同步时把已校验的目录与对象写入同一骨架即可，页面与仓库契约不变。核心代码：`data/cache/{CacheModels,LocalCacheStore,DemoCacheRepository}.kt`。

## 1. 分层职责与数据形态

| 层 | 内容 | 存储形态 | 预算口径 |
|---|---|---|---|
| **L0_CATALOG** | 轻量条目元数据索引：`itemId/title/scope/kind/folderId/folderName/tags/source/author/publishedAt/mediaBytes/status` + 访问序；**不含正文、摘要、图片字节** | 内存 `CatalogRecord` + 索引文件 `CATALOG` 段；按编码后索引行字节计入 L0 | 独立小上限 16 MiB（默认），不占 L1+L2 媒体预算 |
| **L1_METADATA** | 条目详情/剪藏正文/批注等小对象：键 → 字节内容 + SHA-256/类型/世代/校验时间 | 索引 `ENTRY` 段 + `objects/l1_metadata/<sha256(key)>.bin` | ≤ 128 MiB |
| **L2_MEDIA** | 缩略图/媒体文件等大对象：键 → 字节内容 + SHA-256/类型/世代/校验时间 | 索引 `ENTRY` 段 + `objects/l2_media/<sha256(key)>.bin` | ≤ `总预算 - L1 上限`（默认 1,865,782,272 B） |

- 键约定：`CacheKeys.l1Metadata(itemId)`、`CacheKeys.l2Media(itemId)`（层内唯一；M3 可扩展多尺寸后缀）。
- 查询：L0 支持按 `text`（标题/标签/文件夹/来源/作者，空白分词全部命中）、`scope`、`status`、`folderId`、`tag` 过滤，为后续本地搜索与首屏秒开复用。

## 2. 预算与 LRU 淘汰

- `CacheBudgetPolicy(totalBytes = DEFAULT_CACHE_LIMIT_BYTES = 2_000_000_000, l0MaxBytes = 16 MiB, l1MaxBytes = 128 MiB, l2MaxBytes = totalBytes - l1MaxBytes, entryTtlMillis = 0)`。
- 淘汰按 `(lastAccessMillis, accessSeq)` 认定 LRU（同毫秒用递增访问序号保证确定性）；`get`/`touch`/`put` 刷新最近访问。
- `put` 顺序：① 单个对象超过所在层上限或总上限 → 直接拒绝（返回 `false`，不驱逐其他条目）；② 先淘汰同层最旧直到满足该层上限；③ 再跨 L1/L2 淘汰最旧直到 `L1 + L2 ≤ totalBytes`。
- L0 目录按 `l0MaxBytes` 以同样的 LRU 规则淘汰最旧目录记录（演示 41 条远低于上限）。
- 接口：`put`、`get`、`touch`、`remove`、`clearLayer(layer)`、`clearMetadataAndMedia()`（清 L1+L2，**保留 L0 目录与世代**）、`stats()`。

## 3. 缓存状态语义与派生

- `stateOf(itemId)` / `statesFor(ids)` 统一由缓存索引推导，`CacheState` 为唯一真相源：
  - 该条目在 L1/L2 无对象 → `UNCACHED`；
  - 存在任一对象且 `entry.generation == 当前 catalog 世代` 且未超过 `entryTtlMillis` → `CACHED`；
  - 存在但世代不一致，或 `entryTtlMillis > 0` 且 `now - validatedAtMillis > ttl` → `STALE`。
- `markCatalogGeneration(gen)` 模拟 M3 commit/catalog 世代更新：旧世代对象即时推导为 `STALE`，重新校验写入当前世代后恢复 `CACHED`。
- **全应用一致策略**：图库/剪藏列表、筛选、阅读器/看图信息面板与设置页统计共用 `CacheStateSource`（`DemoLibraryRepository(cacheStates)` 读取时按索引映射 `cacheState`）。演示种子使初始推导状态与演示数据逐条一致；清理后全局统一变为 `UNCACHED`。

## 4. 持久化位置与原子写

- 注入根目录：App 使用 `filesDir/cache/fullfold-layer/`（`DemoCacheRepository.createAppStore`），可删重建，不读真实用户图库/正式配置；JVM 单测注入临时目录。
- 索引 `cache-index.txt` 为确定性纯文本（首行 `FULLFOLD_CACHE_V1`，后续 `GEN`/`SEQ`/`CATALOG`/`ENTRY` 段，字段百分号转义、TAB 分隔）。写入先写 `.tmp` 再 `Files.move(..., REPLACE_EXISTING, ATOMIC_MOVE)` 原子替换；payload 同样先写临时文件再原子改名。
- 启动读回索引与统计/状态；索引缺失或损坏（头部/字段/枚举不合法）→ 清空内存并丢弃 `objects/`，安全重建为空，由 `DemoCacheRepository` 重新播种演示目录；payload 缺失或长度不符的条目在加载时丢弃，读取时 SHA-256 不符则自愈移除该条目，不崩溃。
- 演示种子无 `get` 读取时不会凭记忆更新索引；`touch`/`put`/`remove`/`clear*`/`markCatalogGeneration` 会落盘。

## 5. 演示种子口径（不接云）

`DemoCacheSeed` 从 `DemoGalleryData.items`（31 条）与 `DemoClipData.articles`（10 篇）建 L0 目录（41 条），按演示 `cacheState` 写入 L1/L2：

- 演示 `CACHED` → 以当前世代写入；`STALE` → 以 `当前世代 - 1` 写入；`UNCACHED` → 不写入对象。
- L1：8 篇非未缓存剪藏（6 CACHED + 2 STALE），载荷为条目/正文/批注的确定性 UTF-8 文本（真实字节计入统计）。
- L2：25 条非未缓存图库条目（21 CACHED + 4 STALE），载荷为长度等于该条目真实 `fileSizeBytes`（WebP 资源字节）的确定性占位字节，**不是解码图片**；仅用于令分层统计与演示素材体积口径一致。M3 接入后替换为校验通过的媒体字节。
- 初始实测（5554 API 35）：L0 41 条约 13 KB；L1 8 条 11 KB；L2 25 条 1.9 MB；合计 1.9 MB / 2 GB；状态 已缓存 27 · 未缓存 8 · 已过期 6。随包演示资源摘要（2.4 MB）仍独立展示。

## 6. 设置页展示与清理语义

设置「离线缓存」卡（`SettingsScreen.CacheCard`，复用 `FfCard`/`SettingsCard`/`StatusPill`/`FfButton` 与既有 token）展示：总量已用（L1+L2）/ 上限 2 GB 与进度条、分层统计（L0 目录条数与字节、L1 元数据条数与字节、L2 媒体条数与字节）、推导状态计数（已缓存/未缓存/已过期）、W14 随包资源摘要、清理按钮与说明。

- 「清理演示缓存」：`MainViewModel.clearDemoCache()` 清 `DemoImageLoader` 内存解码缓存 + `clearMetadataAndMedia()`（清 L1/L2，保留 L0 目录与世代）+ 刷新统计 + 重载图库/剪藏分页；清理后统计归零、状态全部 `UNCACHED`，按钮变「已清理」并保持提示；重启后仍为空、不重新播种（L0 保留）。
- 平板横屏两列保持缓存卡在右列首位，`compact` 间距下「清理演示缓存」仍在首屏完整可见。

## 7. M3 接入路径与待办

- 替换 `CacheRepository` 的演示播种实现：真实同步拉取 `head → commit → tree` 并校验后写入 L0 目录（按提交世代递增 `markCatalogGeneration`），按可见区/打开动作为 L1（正文/详情）与 L2（受限尺寸缩略图/封面）`put`。
- 目录/预览对象协议与只读凭据到位前（见 `TECH_PLAN.md` §6），本骨架不联网、不替同步协议做假设。
- 后续可补：按库/端点隔离缓存根、真实缩略图多尺寸键、低空间主动回收策略、WorkManager/后台补拉与 `entryTtlMillis` 策略启用。
