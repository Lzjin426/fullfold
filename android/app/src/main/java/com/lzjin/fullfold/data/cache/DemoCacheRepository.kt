package com.lzjin.fullfold.data.cache

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.DemoClipData
import com.lzjin.fullfold.data.DemoGalleryData
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * 演示缓存种子（无云、无网络）：从随包合成演示数据构建 L0 目录，并按演示条目的 `cacheState`
 * 播种 L1（剪藏详情/正文文本）与 L2（图库媒体占位载荷）。
 *
 * 口径：
 * - L2 载荷是长度等于演示条目 `fileSizeBytes`（叠图库真实 WebP 字节数）的确定性占位字节，不是解码后的图片；
 *   仅用于让分层统计与 2.4 MB 演示素材总量口径一致，M3 接入后写入经校验的真实媒体字节。
 * - STALE 条目以 `generation - 1` 写入，CACHED 以当前 `generation` 写入；因此推导状态与演示数据完全一致。
 */
object DemoCacheSeed {

    const val L2_CONTENT_TYPE = "image/webp"
    const val L1_CONTENT_TYPE = "text/plain; charset=utf-8"

    fun seed(store: LocalCacheStore) {
        val current = store.generation
        val stale = current - 1L
        DemoGalleryData.items.forEach { item ->
            store.upsertCatalogRecord(item.toCatalogRecord())
            if (item.cacheState != CacheState.UNCACHED) {
                store.put(
                    layer = CacheLayer.L2_MEDIA,
                    key = CacheKeys.l2Media(item.id),
                    itemId = item.id,
                    bytes = placeholderMediaBytes(item),
                    contentType = L2_CONTENT_TYPE,
                    generation = if (item.cacheState == CacheState.CACHED) current else stale,
                )
            }
        }
        DemoClipData.articles.forEach { article ->
            store.upsertCatalogRecord(article.toCatalogRecord())
            if (article.cacheState != CacheState.UNCACHED) {
                store.put(
                    layer = CacheLayer.L1_METADATA,
                    key = CacheKeys.l1Metadata(article.id),
                    itemId = article.id,
                    bytes = clipDetailBytes(article),
                    contentType = L1_CONTENT_TYPE,
                    generation = if (article.cacheState == CacheState.CACHED) current else stale,
                )
            }
        }
    }

    private fun GalleryItem.toCatalogRecord(): CatalogRecord = CatalogRecord(
        itemId = id,
        title = title,
        scope = LibraryScope.GALLERY,
        kind = mediaType.name,
        folderId = folderId,
        folderName = folderName,
        tags = tags,
        source = source,
        author = "",
        publishedAt = addedAt,
        mediaBytes = fileSizeBytes,
        status = status,
    )

    private fun ClipArticle.toCatalogRecord(): CatalogRecord = CatalogRecord(
        itemId = id,
        title = title,
        scope = LibraryScope.CLIPS,
        kind = "CLIP",
        folderId = folderId,
        folderName = folderName,
        tags = tags,
        source = source,
        author = author,
        publishedAt = publishedAt,
        mediaBytes = 0L,
        status = status,
    )

    private fun placeholderMediaBytes(item: GalleryItem): ByteArray {
        val size = item.fileSizeBytes.coerceAtLeast(1L).let { minOf(it, Int.MAX_VALUE.toLong()).toInt() }
        val header = "FULLFOLD-DEMO-L2 ${item.id} ${item.mediaType.name} ${item.width}x${item.height}\n"
            .toByteArray(Charsets.UTF_8)
        return ByteArray(size) { index ->
            if (index < header.size) header[index] else ((index * 31 + 17) and 0xFF).toByte()
        }
    }

    private fun clipDetailBytes(article: ClipArticle): ByteArray = buildString {
        appendLine("id=${article.id}")
        appendLine("title=${article.title}")
        appendLine("source=${article.source}")
        appendLine("author=${article.author}")
        appendLine("publishedAt=${article.publishedAt}")
        appendLine("folder=${article.folderName}")
        appendLine("tags=${article.tags.joinToString(",")}")
        appendLine("readingMinutes=${article.readingMinutes}")
        appendLine("summary=${article.summary}")
        article.blocks.forEach { block ->
            when (block) {
                is com.lzjin.fullfold.data.ArticleBlock.Heading -> appendLine("h: ${block.text}")
                is com.lzjin.fullfold.data.ArticleBlock.Paragraph ->
                    appendLine("p: ${block.runs.joinToString("") { it.text }}")
                is com.lzjin.fullfold.data.ArticleBlock.Figure -> appendLine("fig: ${block.caption}")
                is com.lzjin.fullfold.data.ArticleBlock.Pair ->
                    appendLine("pair: ${block.leftCaption} | ${block.rightCaption}")
            }
        }
        article.annotations.forEach { annotation ->
            appendLine("note[${annotation.index}/${annotation.tone}]: ${annotation.quote} -> ${annotation.note}")
        }
    }.toByteArray(Charsets.UTF_8)
}

/** 缓存门面契约：M3 以真实同步实现替换演示播种，页面与仓库只依赖本接口语义。 */
interface CacheRepository : CacheStateSource {
    val stats: StateFlow<CacheStats>

    fun statesFor(itemIds: List<String>): Map<String, CacheState>

    fun queryCatalog(
        text: String? = null,
        scope: LibraryScope? = null,
        status: ItemStatus? = null,
        folderId: String? = null,
        tag: String? = null,
    ): List<CatalogRecord>

    fun catalogRecord(itemId: String): CatalogRecord?

    fun markCatalogGeneration(generation: Long)

    fun clearLayer(layer: CacheLayer)

    fun clearMetadataAndMedia()

    fun refresh()
}

/**
 * 演示库缓存管理器：持有 [LocalCacheStore]，首次启动（L0 为空）时用 [DemoCacheSeed] 播种并持久化。
 * 清理只清 L1/L2，保留 L0 目录与世代；重启后读回同一统计与状态。
 */
class DemoCacheRepository(
    private val store: LocalCacheStore,
    private val seedDemoIfEmpty: Boolean = true,
) : CacheRepository {

    private val _stats = MutableStateFlow(store.stats())
    override val stats: StateFlow<CacheStats> = _stats.asStateFlow()

    init {
        if (seedDemoIfEmpty && store.isCatalogEmpty()) {
            DemoCacheSeed.seed(store)
        }
        _stats.value = store.stats()
    }

    override fun stateOf(itemId: String): CacheState = store.stateOf(itemId)

    override fun statesFor(itemIds: List<String>): Map<String, CacheState> = store.statesFor(itemIds)

    override fun queryCatalog(
        text: String?,
        scope: LibraryScope?,
        status: ItemStatus?,
        folderId: String?,
        tag: String?,
    ): List<CatalogRecord> = store.queryCatalog(text, scope, status, folderId, tag)

    override fun catalogRecord(itemId: String): CatalogRecord? = store.catalogRecord(itemId)

    override fun markCatalogGeneration(generation: Long) {
        store.markCatalogGeneration(generation)
        refresh()
    }

    override fun clearLayer(layer: CacheLayer) {
        store.clearLayer(layer)
        refresh()
    }

    override fun clearMetadataAndMedia() {
        store.clearMetadataAndMedia()
        refresh()
    }

    override fun refresh() {
        _stats.value = store.stats()
    }

    companion object {
        /** App 私有目录下的缓存根（可删重建；写入同一 `cache-index.txt` 与 `objects/`）。 */
        const val DEFAULT_CACHE_DIR = "cache/fullfold-layer"

        fun createAppStore(filesDir: File): LocalCacheStore =
            LocalCacheStore(rootDir = File(filesDir, DEFAULT_CACHE_DIR))
    }
}
