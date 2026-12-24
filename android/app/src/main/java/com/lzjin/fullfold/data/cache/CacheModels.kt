package com.lzjin.fullfold.data.cache

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.DEFAULT_CACHE_LIMIT_BYTES
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope

/**
 * 客户端本地缓存分层（M3 真实同步前先搭好的无云骨架）。
 *
 * - [L0_CATALOG]：轻量目录索引（条目元数据，不含正文/媒体字节），单独小上限，不计入 L1+L2 媒体预算；
 * - [L1_METADATA]：条目详情、剪藏正文、批注等小对象；
 * - [L2_MEDIA]：缩略图/媒体文件等大对象。
 */
enum class CacheLayer { L0_CATALOG, L1_METADATA, L2_MEDIA }

/**
 * 缓存预算策略：总量默认 [DEFAULT_CACHE_LIMIT_BYTES]（2 GB，十进制口径）。
 *
 * - L0 目录索引单独上限 [l0MaxBytes]（不占 L1+L2 预算）；
 * - L1 上限 [l1MaxBytes]（128 MiB）；
 * - L2 上限 [l2MaxBytes]（默认 `totalBytes - l1MaxBytes`，占剩余）；
 * - L1 + L2 合计同时受 [totalBytes] 约束；
 * - [entryTtlMillis] > 0 时，写入超过该时长未重新校验的条目推导为 STALE（默认关闭，M3 可按策略启用）。
 */
data class CacheBudgetPolicy(
    val totalBytes: Long = DEFAULT_CACHE_LIMIT_BYTES,
    val l0MaxBytes: Long = 16L * 1024L * 1024L,
    val l1MaxBytes: Long = 128L * 1024L * 1024L,
    val l2MaxBytes: Long = totalBytes - l1MaxBytes,
    val entryTtlMillis: Long = 0L,
) {
    init {
        require(totalBytes > 0L) { "totalBytes must be positive" }
        require(l0MaxBytes >= 0L && l1MaxBytes >= 0L && l2MaxBytes >= 0L) { "layer caps must be non-negative" }
        require(entryTtlMillis >= 0L) { "entryTtlMillis must be non-negative" }
    }

    fun maxBytesOf(layer: CacheLayer): Long = when (layer) {
        CacheLayer.L0_CATALOG -> l0MaxBytes
        CacheLayer.L1_METADATA -> l1MaxBytes
        CacheLayer.L2_MEDIA -> l2MaxBytes
    }
}

/** 单个缓存对象的元信息（payload 字节单独存储/读取）。 */
data class CacheEntryMeta(
    val key: String,
    val layer: CacheLayer,
    val itemId: String,
    val bytes: Long,
    val sha256: String,
    val contentType: String,
    val lastAccessMillis: Long,
    val accessSeq: Long,
    val generation: Long,
    val validatedAtMillis: Long,
)

/** L0 目录索引记录：仅轻量元数据，不含正文与媒体字节。 */
data class CatalogRecord(
    val itemId: String,
    val title: String,
    val scope: LibraryScope,
    val kind: String,
    val folderId: String,
    val folderName: String,
    val tags: List<String>,
    val source: String,
    val author: String,
    val publishedAt: String,
    val mediaBytes: Long,
    val status: ItemStatus,
    val lastAccessMillis: Long = 0L,
    val accessSeq: Long = 0L,
)

data class LayerStats(
    val layer: CacheLayer,
    val usedBytes: Long,
    val entryCount: Int,
    val maxBytes: Long,
)

/** 缓存总览：分层统计 + 由缓存索引推导出的条目状态计数。 */
data class CacheStats(
    val layers: Map<CacheLayer, LayerStats>,
    val l0UsedBytes: Long,
    val l1UsedBytes: Long,
    val l2UsedBytes: Long,
    /** L1 + L2 合计占用（受 [CacheBudgetPolicy.totalBytes] 约束）。 */
    val totalUsedBytes: Long,
    val totalLimitBytes: Long,
    val l0MaxBytes: Long,
    val l1MaxBytes: Long,
    val l2MaxBytes: Long,
    val catalogEntries: Int,
    val l1Entries: Int,
    val l2Entries: Int,
    val cachedCount: Int,
    val uncachedCount: Int,
    val staleCount: Int,
    val generation: Long,
) {
    fun layerOf(layer: CacheLayer): LayerStats = layers.getValue(layer)
}

/**
 * 条目缓存状态的唯一真相源：[DemoLibraryRepository] 与设置页共用，保证列表角标/筛选与统计一致。
 */
interface CacheStateSource {
    fun stateOf(itemId: String): CacheState
}

/** 缓存键约定（层内唯一；M3 真实同步复用同一键规则）。 */
object CacheKeys {
    fun l1Metadata(itemId: String): String = "l1/meta/$itemId"

    fun l2Media(itemId: String): String = "l2/media/$itemId"

    /** 远端条目内 `files/` 文件（如正文配图）的稳定 L2 键：`l2/media/file:<itemId>:<relativePath>`。 */
    fun l2ItemFile(itemId: String, relativePath: String): String =
        l2Media("file:$itemId:$relativePath")
}
