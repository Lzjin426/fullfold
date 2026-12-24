package com.lzjin.fullfold.data

import java.util.Locale
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf

/**
 * 打包资源的只读演示实现：全部数据来自随包合成素材，不访问网络、不读写用户图库。
 * 当后续接入远端只读库时，只需替换本实现，页面与控制器无需改动。
 */
class DemoLibraryRepository : LibraryRepository {

    override val libraryName: String = "Fullfold 演示库"

    private val catalog: List<GalleryItem> = DemoGalleryData.items
    private val folders: List<LibraryFolder> = DemoGalleryData.folders
    private val articles: List<ClipArticle> = DemoClipData.articles
    private val summaries: List<ClipSummary> = articles
        .map(DemoClipData::summaryOf)
        .sortedByDescending { it.publishedAt }

    private val galleryById: Map<String, GalleryItem> = catalog.associateBy { it.id }
    private val articleById: Map<String, ClipArticle> = articles.associateBy { it.id }
    private val summaryById: Map<String, ClipSummary> = summaries.associateBy { it.id }
    private val gallerySearchText: Map<String, String> = catalog.associate { item ->
        item.id to buildString {
            append(item.title).append(' ')
            append(item.folderName).append(' ')
            append(item.source).append(' ')
            append(item.format).append(' ')
            append(item.description).append(' ')
            append(item.tags.joinToString(" "))
        }.lowercase(Locale.ROOT)
    }
    private val clipSearchText: Map<String, String> = articles.associate { article ->
        val summary = summaryById.getValue(article.id)
        article.id to DemoClipData.summarySearchText(summary, article).lowercase(Locale.ROOT)
    }

    private val stats: GalleryStats = GalleryStats(
        totalItems = catalog.size,
        imageItems = catalog.count { it.mediaType == MediaType.IMAGE },
        videoItems = catalog.count { it.mediaType == MediaType.VIDEO },
        favoriteItems = catalog.count { it.isFavorite },
        folderCount = folders.size,
        totalBytes = catalog.sumOf { it.fileSizeBytes },
    )

    private val meta: LibraryMeta = LibraryMeta(
        libraryName = libraryName,
        galleryFolders = folders,
        galleryTags = DemoGalleryData.allTags,
        clipCount = summaries.size,
        totalHighlightCount = articles.sumOf { it.highlightCount },
        totalDemoContentBytes = DEMO_PACKAGE_BYTES,
    )

    override fun observeGalleryStats(): Flow<GalleryStats> = flowOf(stats)

    override fun observeLibraryMeta(): Flow<LibraryMeta> = flowOf(meta)

    override fun observeGallery(filter: GalleryFilter): Flow<List<GalleryItem>> = flowOf(
        catalog.filter { item ->
            (filter.folderId == null || item.folderId == filter.folderId) &&
                (!filter.favoriteOnly || item.isFavorite) &&
                (filter.tags.isEmpty() || filter.tags.all { it in item.tags })
        },
    )

    override fun observeClips(): Flow<List<ClipSummary>> = flowOf(summaries)

    override suspend fun galleryItem(id: String): GalleryItem? = galleryById[id]

    override suspend fun clip(id: String): ClipArticle? = articleById[id]

    override suspend fun search(query: String, scope: SearchScope): SearchResults {
        val tokens = tokenize(query)
        val trimmed = query.trim()
        if (tokens.isEmpty()) return SearchResults.empty(trimmed)

        val gallery = if (scope == SearchScope.CLIPS) {
            emptyList()
        } else {
            catalog.filter { item ->
                val haystack = gallerySearchText[item.id].orEmpty()
                tokens.all { token -> haystack.contains(token) }
            }
        }
        val clips = if (scope == SearchScope.GALLERY) {
            emptyList()
        } else {
            summaries.filter { summary ->
                val haystack = clipSearchText[summary.id].orEmpty()
                tokens.all { token -> haystack.contains(token) }
            }
        }
        return SearchResults(query = trimmed, gallery = gallery, clips = clips)
    }

    override suspend fun refresh() {
        // 随包只读演示库，无远端可刷新。
    }

    private fun tokenize(query: String): List<String> = query
        .trim()
        .lowercase(Locale.ROOT)
        .split(WHITESPACE)
        .filter { it.isNotEmpty() }

    private companion object {
        val WHITESPACE = Regex("\\s+")

        /** 32 个打包展示素材（jpg/png/webp）原始字节数之和，与 assets/demo/images 一致。 */
        const val DEMO_PACKAGE_BYTES = 2_819_032L
    }
}
