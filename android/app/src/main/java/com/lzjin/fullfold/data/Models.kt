package com.lzjin.fullfold.data

/** 资料库的两个只读空间。 */
enum class LibraryScope { GALLERY, CLIPS }

enum class MediaType { IMAGE, VIDEO }

/** 搜索范围：全部 / 图像 / 剪藏。 */
enum class SearchScope { ALL, GALLERY, CLIPS }

enum class HighlightTone { YELLOW, BLUE }

/**
 * 条目生命周期，对齐桌面「收件箱 / 全部 / 归档」三态与只读回收站：
 * - [INBOX]：新进入收件箱，出现在「收件箱」与「全部」；
 * - [NORMAL]：普通条目，只出现在「全部」；
 * - [ARCHIVED]：归档，只出现在「归档」，不出现在「全部」；
 * - [TRASHED]：软删除，只出现在只读回收站，手机端不可恢复或永久删除。
 */
enum class ItemStatus {
    INBOX,
    NORMAL,
    ARCHIVED,
    TRASHED,
    ;

    /** 「全部」视图包含的条目（不含归档与回收站）。 */
    val inAll: Boolean
        get() = this == INBOX || this == NORMAL
}

/** 条目在本机的离线缓存状态，供真实同步接入后的离线可用性提示复用。 */
enum class CacheState { CACHED, UNCACHED, STALE }

/** 库类型：随包演示库，或经 Worker v1 / `qm_` 只读连接的远端库。 */
enum class LibraryKind { DEMO, REMOTE_WORKER }

/** 当前所连资料库的只读身份信息。 */
data class LibraryIdentity(
    val libraryId: String,
    val name: String,
    val kind: LibraryKind,
    val readOnly: Boolean,
    val version: String,
    val commitHash: String,
)

/** 顶部纯文字标签的三个状态视图。 */
enum class StatusView { INBOX, ALL, ARCHIVE }

/** 单个维度（状态 / 文件夹 / 标签 / 回收站）的筛选选择。 */
sealed interface FilterSelection {
    data class Status(val view: StatusView) : FilterSelection

    data class Folder(val folderId: String) : FilterSelection

    data class Tag(val tag: String) : FilterSelection

    data object Trash : FilterSelection
}

data class LibraryFolder(
    val id: String,
    val name: String,
    val scope: LibraryScope,
    val colorArgb: Long,
)

/** 图库筛选：状态/文件夹/标签/回收站单选，另可叠加缓存状态筛选（供 M2 复用）。 */
data class GalleryFilter(
    val selection: FilterSelection = FilterSelection.Status(StatusView.ALL),
    val cacheStates: Set<CacheState> = emptySet(),
) {
    val isRefined: Boolean
        get() = selection != FilterSelection.Status(StatusView.ALL) || cacheStates.isNotEmpty()
}

/** 剪藏筛选：与图库同构，保持跨端语义一致。 */
data class ClipFilter(
    val selection: FilterSelection = FilterSelection.Status(StatusView.ALL),
    val cacheStates: Set<CacheState> = emptySet(),
)

data class GalleryItem(
    val id: String,
    val title: String,
    val assetPath: String,
    val width: Int,
    val height: Int,
    val folderId: String,
    val folderName: String,
    val tags: List<String>,
    /** 数据模型保留收藏字段，但 v3 界面不展示收藏入口或星标。 */
    val isFavorite: Boolean,
    val mediaType: MediaType,
    val durationSeconds: Int?,
    val format: String,
    val source: String,
    val addedAt: String,
    val fileSizeBytes: Long,
    val description: String,
    val status: ItemStatus = ItemStatus.NORMAL,
    val cacheState: CacheState = CacheState.CACHED,
)

data class ClipSummary(
    val id: String,
    val title: String,
    val source: String,
    val author: String,
    val publishedAt: String,
    val coverAsset: String,
    val folderId: String,
    val folderName: String,
    val summary: String,
    val tags: List<String>,
    val highlightCount: Int,
    val readingMinutes: Int,
    val status: ItemStatus = ItemStatus.NORMAL,
    val cacheState: CacheState = CacheState.CACHED,
)

data class TextRun(
    val text: String,
    val tone: HighlightTone? = null,
    val annotationIndex: Int? = null,
)

sealed interface ArticleBlock {
    data class Heading(val text: String) : ArticleBlock
    data class Paragraph(val runs: List<TextRun>) : ArticleBlock
    data class Figure(
        val assetPath: String,
        val caption: String,
    ) : ArticleBlock

    data class Pair(
        val leftAsset: String,
        val leftCaption: String,
        val rightAsset: String,
        val rightCaption: String,
    ) : ArticleBlock
}

data class Annotation(
    val index: Int,
    val tone: HighlightTone,
    val quote: String,
    val note: String,
)

data class ClipArticle(
    val id: String,
    val title: String,
    val source: String,
    val author: String,
    val publishedAt: String,
    val coverAsset: String,
    val folderId: String,
    val folderName: String,
    val summary: String,
    val tags: List<String>,
    val readingMinutes: Int,
    val blocks: List<ArticleBlock>,
    val annotations: List<Annotation>,
    val status: ItemStatus = ItemStatus.NORMAL,
    val cacheState: CacheState = CacheState.CACHED,
) {
    val highlightCount: Int
        get() = annotations.size
}

/** 收件箱 / 全部 / 归档 / 回收站四类数量。 */
data class LibraryCounts(
    val all: Int,
    val inbox: Int,
    val archived: Int,
    val trashed: Int,
)

/** 一个资料库空间下所有筛选维度的计数与选项。 */
data class ScopeFacets(
    val folders: List<LibraryFolder>,
    val folderCounts: Map<String, Int>,
    val tags: List<String>,
    val tagCounts: Map<String, Int>,
    val counts: LibraryCounts,
)

data class LibraryMeta(
    val identity: LibraryIdentity,
    val gallery: ScopeFacets,
    val clips: ScopeFacets,
    val totalHighlightCount: Int,
    val totalDemoContentBytes: Long,
    val cacheLimitBytes: Long,
)

/** 确定性分页结果：顺序由数据层固定，分页在数据层完成，界面只负责逐页追加。 */
data class PagedResult<T>(
    val items: List<T>,
    val offset: Int,
    val limit: Int,
    val total: Int,
) {
    val hasMore: Boolean
        get() = offset + items.size < total

    val nextOffset: Int?
        get() = if (hasMore) offset + items.size else null
}

data class SearchResults(
    val query: String,
    val gallery: List<GalleryItem>,
    val clips: List<ClipSummary>,
) {
    val total: Int
        get() = gallery.size + clips.size

    companion object {
        fun empty(query: String) = SearchResults(query = query, gallery = emptyList(), clips = emptyList())
    }
}

/** 缓存上限默认值：2 GB（十进制口径，与展示素材体积一致）。 */
const val DEFAULT_CACHE_LIMIT_BYTES: Long = 2_000_000_000L
