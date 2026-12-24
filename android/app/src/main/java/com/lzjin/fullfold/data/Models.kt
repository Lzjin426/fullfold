package com.lzjin.fullfold.data

/** 资料库的两个只读空间。 */
enum class LibraryScope { GALLERY, CLIPS }

enum class MediaType { IMAGE, VIDEO }

enum class SearchScope { ALL, GALLERY, CLIPS }

enum class HighlightTone { YELLOW, BLUE }

data class LibraryFolder(
    val id: String,
    val name: String,
    val scope: LibraryScope,
    val colorArgb: Long,
)

data class GalleryFilter(
    val folderId: String? = null,
    val favoriteOnly: Boolean = false,
    val tags: Set<String> = emptySet(),
) {
    val isActive: Boolean
        get() = folderId != null || favoriteOnly || tags.isNotEmpty()
}

data class GalleryItem(
    val id: String,
    val title: String,
    val assetPath: String,
    val width: Int,
    val height: Int,
    val folderId: String,
    val folderName: String,
    val tags: List<String>,
    val isFavorite: Boolean,
    val mediaType: MediaType,
    val durationSeconds: Int?,
    val format: String,
    val source: String,
    val addedAt: String,
    val fileSizeBytes: Long,
    val description: String,
)

data class GalleryStats(
    val totalItems: Int,
    val imageItems: Int,
    val videoItems: Int,
    val favoriteItems: Int,
    val folderCount: Int,
    val totalBytes: Long,
)

data class ClipSummary(
    val id: String,
    val title: String,
    val source: String,
    val author: String,
    val publishedAt: String,
    val coverAsset: String,
    val folderName: String,
    val summary: String,
    val tags: List<String>,
    val highlightCount: Int,
    val readingMinutes: Int,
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
    val folderName: String,
    val summary: String,
    val tags: List<String>,
    val readingMinutes: Int,
    val blocks: List<ArticleBlock>,
    val annotations: List<Annotation>,
) {
    val highlightCount: Int
        get() = annotations.size

    fun searchableText(): String = buildString {
        append(title).append(' ')
        append(source).append(' ')
        append(author).append(' ')
        append(folderName).append(' ')
        append(summary).append(' ')
        append(tags.joinToString(" ")).append(' ')
        blocks.forEach { block ->
            when (block) {
                is ArticleBlock.Heading -> append(block.text).append(' ')
                is ArticleBlock.Paragraph -> block.runs.forEach { append(it.text).append(' ') }
                is ArticleBlock.Figure -> append(block.caption).append(' ')
                is ArticleBlock.Pair -> {
                    append(block.leftCaption).append(' ')
                    append(block.rightCaption).append(' ')
                }
            }
        }
        annotations.forEach { annotation ->
            append(annotation.quote).append(' ')
            append(annotation.note).append(' ')
        }
    }
}

data class LibraryMeta(
    val libraryName: String,
    val galleryFolders: List<LibraryFolder>,
    val galleryTags: List<String>,
    val clipCount: Int,
    val totalHighlightCount: Int,
    val totalDemoContentBytes: Long,
)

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
