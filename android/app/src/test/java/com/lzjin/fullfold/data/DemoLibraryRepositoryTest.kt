package com.lzjin.fullfold.data

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DemoLibraryRepositoryTest {

    private val repository = DemoLibraryRepository()

    @Test
    fun galleryCatalogMatchesDemoContract() = runBlocking {
        val items = repository.observeGallery(GalleryFilter()).first()
        val stats = repository.observeGalleryStats().first()
        val meta = repository.observeLibraryMeta().first()

        assertEquals(28, items.size)
        assertEquals(items.size, items.map { it.id }.toSet().size)
        assertEquals(28, stats.totalItems)
        assertEquals(25, stats.imageItems)
        assertEquals(3, stats.videoItems)
        assertEquals(8, stats.favoriteItems)
        assertEquals(4, stats.folderCount)
        assertEquals(28, stats.imageItems + stats.videoItems)
        assertEquals(items.sumOf { it.fileSizeBytes }, stats.totalBytes)
        assertEquals(items.size, meta.galleryFolders.sumOf { folder ->
            items.count { it.folderId == folder.id }
        })

        assertTrue(items.all { it.assetPath.startsWith("${DemoGalleryData.IMAGE_DIR}/") })
        assertTrue(items.all { it.width > 0 && it.height > 0 && it.fileSizeBytes > 0L })
        assertTrue(items.all { it.title.isNotBlank() && it.folderName.isNotBlank() && it.tags.isNotEmpty() })
        assertTrue(
            items.filter { it.mediaType == MediaType.VIDEO }
                .all { (it.durationSeconds ?: 0) > 0 },
        )
        assertTrue(
            items.filter { it.mediaType == MediaType.IMAGE }
                .all { it.durationSeconds == null },
        )
        assertEquals(2_819_032L, meta.totalDemoContentBytes)
        assertEquals(5, meta.clipCount)
        assertEquals(8, meta.totalHighlightCount)
    }

    @Test
    fun galleryFiltersCombineFolderFavoriteAndTags() = runBlocking {
        val architecture = DemoGalleryData.folderArchitecture.id
        val inFolder = repository.observeGallery(GalleryFilter(folderId = architecture)).first()
        assertTrue(inFolder.isNotEmpty())
        assertEquals(12, inFolder.size)
        assertTrue(inFolder.all { it.folderId == architecture })

        val favorites = repository.observeGallery(GalleryFilter(favoriteOnly = true)).first()
        assertEquals(8, favorites.size)
        assertTrue(favorites.all { it.isFavorite })

        val tagged = repository.observeGallery(
            GalleryFilter(tags = setOf("建筑", "蓝色")),
        ).first()
        assertTrue(tagged.isNotEmpty())
        assertTrue(tagged.all { "建筑" in it.tags && "蓝色" in it.tags })

        val combined = repository.observeGallery(
            GalleryFilter(
                folderId = architecture,
                favoriteOnly = true,
                tags = setOf("建筑"),
            ),
        ).first()
        assertTrue(combined.isNotEmpty())
        assertTrue(combined.all { it.folderId == architecture && it.isFavorite && "建筑" in it.tags })

        val none = repository.observeGallery(
            GalleryFilter(folderId = architecture, tags = setOf("自然")),
        ).first()
        assertTrue(none.isEmpty())
    }

    @Test
    fun clipsExposeReadOnlyAnnotationsAndMediaBlocks() = runBlocking {
        val summaries = repository.observeClips().first()
        assertEquals(5, summaries.size)
        assertEquals(summaries.map { it.id }.toSet().size, summaries.size)
        assertEquals(summaries.sortedByDescending { it.publishedAt }, summaries)

        summaries.forEach { summary ->
            assertTrue(summary.highlightCount >= 1)
            val clip = repository.clip(summary.id)
            assertNotNull(clip)
            val article = requireNotNull(clip)
            assertEquals(summary.title, article.title)
            assertEquals(summary.highlightCount, article.annotations.size)
            assertEquals(
                summary.highlightCount,
                article.blocks
                    .filterIsInstance<ArticleBlock.Paragraph>()
                    .flatMap { it.runs }
                    .count { it.tone != null },
            )

            val referencedIndexes = article.blocks
                .filterIsInstance<ArticleBlock.Paragraph>()
                .flatMap { it.runs }
                .mapNotNull { it.annotationIndex }
                .toSet()
            assertEquals(article.annotations.map { it.index }.toSet(), referencedIndexes)

            val highlightedTexts = article.blocks
                .filterIsInstance<ArticleBlock.Paragraph>()
                .flatMap { it.runs }
                .filter { it.tone != null }
                .map { it.text }
                .toSet()
            assertEquals(article.annotations.map { it.quote }.toSet(), highlightedTexts)

            val imageCount = article.blocks.sumOf { block ->
                when (block) {
                    is ArticleBlock.Figure -> 1
                    is ArticleBlock.Pair -> 2
                    else -> 0
                }
            }
            assertTrue("clip ${article.id} should have 2-3 images", imageCount in 2..3)
            article.annotations.forEach { annotation ->
                assertTrue(annotation.note.isNotBlank())
                assertTrue(annotation.index in 1..article.annotations.size)
            }
        }
    }

    @Test
    fun searchMatchesTitleTagsBodySourceAndScope() = runBlocking {
        val titleMatch = repository.search("钴蓝", SearchScope.GALLERY)
        assertTrue(titleMatch.gallery.any { "钴蓝" in it.title })
        assertTrue(titleMatch.clips.isEmpty())

        val bodyMatch = repository.search("可以回看的线索", SearchScope.CLIPS)
        assertEquals(listOf("clip_digital_minus"), bodyMatch.clips.map { it.id })
        assertTrue(bodyMatch.gallery.isEmpty())

        val tagMatch = repository.search("整理", SearchScope.CLIPS)
        assertTrue(tagMatch.clips.any { "整理" in it.tags })

        val sourceMatch = repository.search("慢速摄影", SearchScope.CLIPS)
        assertEquals(listOf("clip_waiting_camera"), sourceMatch.clips.map { it.id })

        val allScopes = repository.search("色彩", SearchScope.ALL)
        assertTrue(allScopes.gallery.isNotEmpty())
        assertTrue(allScopes.clips.isNotEmpty())

        val galleryOnly = repository.search("色彩", SearchScope.GALLERY)
        assertTrue(galleryOnly.gallery.isNotEmpty())
        assertTrue(galleryOnly.clips.isEmpty())

        val clipsOnly = repository.search("色彩", SearchScope.CLIPS)
        assertTrue(clipsOnly.clips.isNotEmpty())
        assertTrue(clipsOnly.gallery.isEmpty())

        val multiToken = repository.search("建筑 蓝色", SearchScope.GALLERY)
        assertTrue(multiToken.gallery.isNotEmpty())
        assertTrue(multiToken.gallery.all { "建筑" in it.tags && "蓝色" in it.tags })

        assertEquals(0, repository.search("   ", SearchScope.ALL).total)
        assertEquals(0, repository.search("不存在的关键词xyz", SearchScope.ALL).total)
        assertTrue(repository.search(" 钴蓝 ", SearchScope.GALLERY).gallery.isNotEmpty())
    }

    @Test
    fun detailLookupsReturnNullForMissingIds() = runBlocking {
        val first = repository.observeGallery(GalleryFilter()).first().first()
        assertEquals(first, repository.galleryItem(first.id))
        assertNull(repository.galleryItem("missing-item"))

        val firstClip = repository.observeClips().first().first()
        assertNotNull(repository.clip(firstClip.id))
        assertNull(repository.clip("missing-clip"))

        assertEquals(repository.observeGalleryStats().first(), repository.observeGalleryStats().first())
        assertFalse(first.assetPath.isBlank())
    }
}
