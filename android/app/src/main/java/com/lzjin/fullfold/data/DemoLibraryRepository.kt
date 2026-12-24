package com.lzjin.fullfold.data

import com.lzjin.fullfold.data.cache.CacheStateSource
import java.util.Locale
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf

/**
 * 打包资源的只读演示实现：全部数据来自随包合成素材，不访问网络、不读写用户图库。
 * 当后续接入远端只读库时，只需替换本实现，页面与控制器无需改动。
 *
 * 契约要点：
 * - 顺序确定：图库按演示目录固定顺序，剪藏按发布时间倒序（同日按 id 升序）；
 * - 分页在数据层完成，越界页返回空列表并带真实 total；
 * - 搜索仅匹配已同步元数据（标题/标签/文件夹/来源/作者），不读取摘要与正文；
 * - 回收站只读，条目不会出现在「全部 / 收件箱 / 归档」、文件夹、标签与搜索结果中。
 */
class DemoLibraryRepository(
    /**
     * 可选缓存状态源：注入后列表/详情/搜索的 `cacheState` 统一由本地缓存索引推导；
     * 未注入（如既有单测）时保持演示数据自带状态。
     */
    private val cacheStates: CacheStateSource? = null,
) : LibraryRepository {

    override val identity: LibraryIdentity = LibraryIdentity(
        libraryId = "lib_demo_fullfold",
        name = "Fullfold 演示库",
        kind = LibraryKind.DEMO,
        readOnly = true,
        version = "1",
        commitHash = "d3e0c0de4f0c4d2b8a6e5f1c2b3a4d5e6f708192",
    )

    private val catalog: List<GalleryItem> = DemoGalleryData.items
    private val articles: List<ClipArticle> = DemoClipData.articles
    private val summaries: List<ClipSummary> = articles
        .map(DemoClipData::summaryOf)
        .sortedWith(compareByDescending<ClipSummary> { it.publishedAt }.thenBy { it.id })

    private val galleryById: Map<String, GalleryItem> = catalog.associateBy { it.id }
    private val articleById: Map<String, ClipArticle> = articles.associateBy { it.id }

    /** 图库搜索索引：只包含已同步元数据字段，不含描述。 */
    private val gallerySearchText: Map<String, String> = catalog.associate { item ->
        item.id to buildString {
            append(item.title).append(' ')
            append(item.tags.joinToString(" ")).append(' ')
            append(item.folderName).append(' ')
            append(item.source)
        }.lowercase(Locale.ROOT)
    }

    /** 剪藏搜索索引：只包含已同步元数据字段，不含摘要、正文与批注。 */
    private val clipSearchText: Map<String, String> = summaries.associate { summary ->
        summary.id to buildString {
            append(summary.title).append(' ')
            append(summary.tags.joinToString(" ")).append(' ')
            append(summary.folderName).append(' ')
            append(summary.source).append(' ')
            append(summary.author)
        }.lowercase(Locale.ROOT)
    }

    private val meta: LibraryMeta = buildMeta()

    override fun observeLibraryMeta(): Flow<LibraryMeta> = flowOf(meta)

    override suspend fun pageGallery(
        filter: GalleryFilter,
        offset: Int,
        limit: Int,
    ): PagedResult<GalleryItem> {
        val filtered = catalog.asSequence().map { it.withDerivedCacheState() }.filter { item ->
            matchesGallerySelection(item, filter.selection) &&
                (filter.cacheStates.isEmpty() || item.cacheState in filter.cacheStates)
        }.toList()
        return paginate(filtered, offset, limit)
    }

    override suspend fun pageClips(
        filter: ClipFilter,
        offset: Int,
        limit: Int,
    ): PagedResult<ClipSummary> {
        val filtered = summaries.asSequence().map { it.withDerivedCacheState() }.filter { summary ->
            matchesClipSelection(summary, filter.selection) &&
                (filter.cacheStates.isEmpty() || summary.cacheState in filter.cacheStates)
        }.toList()
        return paginate(filtered, offset, limit)
    }

    override suspend fun galleryItem(id: String): GalleryItem? = galleryById[id]?.withDerivedCacheState()

    override suspend fun clip(id: String): ClipArticle? = articleById[id]?.withDerivedCacheState()

    override suspend fun search(query: String, scope: SearchScope): SearchResults {
        val tokens = tokenize(query)
        val trimmed = query.trim()
        if (tokens.isEmpty()) return SearchResults.empty(trimmed)

        val gallery = if (scope == SearchScope.CLIPS) {
            emptyList()
        } else {
            catalog.asSequence().map { it.withDerivedCacheState() }.filter { item ->
                item.status.inAll && tokens.all { token -> gallerySearchText[item.id].orEmpty().contains(token) }
            }.toList()
        }
        val clips = if (scope == SearchScope.GALLERY) {
            emptyList()
        } else {
            summaries.asSequence().map { it.withDerivedCacheState() }.filter { summary ->
                summary.status.inAll && tokens.all { token -> clipSearchText[summary.id].orEmpty().contains(token) }
            }.toList()
        }
        return SearchResults(query = trimmed, gallery = gallery, clips = clips)
    }

    override suspend fun refresh() {
        // 随包只读演示库，无远端可刷新。
    }

    private fun GalleryItem.withDerivedCacheState(): GalleryItem =
        cacheStates?.let { copy(cacheState = it.stateOf(id)) } ?: this

    private fun ClipSummary.withDerivedCacheState(): ClipSummary =
        cacheStates?.let { copy(cacheState = it.stateOf(id)) } ?: this

    private fun ClipArticle.withDerivedCacheState(): ClipArticle =
        cacheStates?.let { copy(cacheState = it.stateOf(id)) } ?: this

    private fun matchesGallerySelection(item: GalleryItem, selection: FilterSelection): Boolean =
        when (selection) {
            is FilterSelection.Status -> matchesStatus(item.status, selection.view)
            is FilterSelection.Folder -> item.status.inAll && item.folderId == selection.folderId
            is FilterSelection.Tag -> item.status.inAll && selection.tag in item.tags
            FilterSelection.Trash -> item.status == ItemStatus.TRASHED
        }

    private fun matchesClipSelection(summary: ClipSummary, selection: FilterSelection): Boolean =
        when (selection) {
            is FilterSelection.Status -> matchesStatus(summary.status, selection.view)
            is FilterSelection.Folder -> summary.status.inAll && summary.folderId == selection.folderId
            is FilterSelection.Tag -> summary.status.inAll && selection.tag in summary.tags
            FilterSelection.Trash -> summary.status == ItemStatus.TRASHED
        }

    private fun matchesStatus(status: ItemStatus, view: StatusView): Boolean = when (view) {
        StatusView.INBOX -> status == ItemStatus.INBOX
        StatusView.ALL -> status.inAll
        StatusView.ARCHIVE -> status == ItemStatus.ARCHIVED
    }

    private fun <T> paginate(items: List<T>, offset: Int, limit: Int): PagedResult<T> {
        val safeOffset = offset.coerceAtLeast(0)
        val safeLimit = limit.coerceIn(1, LibraryRepository.MAX_PAGE_SIZE)
        val page = if (safeOffset >= items.size) {
            emptyList()
        } else {
            items.subList(safeOffset, minOf(safeOffset + safeLimit, items.size))
        }
        return PagedResult(
            items = page,
            offset = safeOffset,
            limit = safeLimit,
            total = items.size,
        )
    }

    private fun buildMeta(): LibraryMeta {
        val activeGallery = catalog.filter { it.status.inAll }
        val activeClips = summaries.filter { it.status.inAll }

        val galleryFacets = ScopeFacets(
            folders = DemoGalleryData.folders,
            folderCounts = DemoGalleryData.folders.associate { folder ->
                folder.id to activeGallery.count { it.folderId == folder.id }
            },
            tags = DemoGalleryData.activeTags,
            tagCounts = DemoGalleryData.activeTags.associateWith { tag ->
                activeGallery.count { tag in it.tags }
            },
            counts = countsOf(catalog.map { it.status }),
        )
        val clipCounts = countsOf(summaries.map { it.status })
        val clipFacets = ScopeFacets(
            folders = DemoClipData.folders,
            folderCounts = DemoClipData.folders.associate { folder ->
                folder.id to activeClips.count { it.folderId == folder.id }
            },
            tags = activeClips.flatMap { it.tags }.distinct(),
            tagCounts = activeClips.flatMap { it.tags }.distinct().associateWith { tag ->
                activeClips.count { tag in it.tags }
            },
            counts = clipCounts,
        )

        return LibraryMeta(
            identity = identity,
            gallery = galleryFacets,
            clips = clipFacets,
            totalHighlightCount = activeClips.sumOf { it.highlightCount },
            totalDemoContentBytes = DEMO_PACKAGE_BYTES,
            cacheLimitBytes = DEFAULT_CACHE_LIMIT_BYTES,
        )
    }

    private fun countsOf(statuses: List<ItemStatus>): LibraryCounts = LibraryCounts(
        all = statuses.count { it.inAll },
        inbox = statuses.count { it == ItemStatus.INBOX },
        archived = statuses.count { it == ItemStatus.ARCHIVED },
        trashed = statuses.count { it == ItemStatus.TRASHED },
    )

    private fun tokenize(query: String): List<String> = query
        .trim()
        .lowercase(Locale.ROOT)
        .split(WHITESPACE)
        .filter { it.isNotEmpty() }

    private companion object {
        val WHITESPACE = Regex("\\s+")

        /** 32 个打包展示素材（全部为 webp）原始字节数之和，与 assets/demo/images 一致。 */
        const val DEMO_PACKAGE_BYTES = 2_436_872L
    }
}
