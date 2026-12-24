package com.lzjin.fullfold.data

import java.io.File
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

    private suspend fun allGallery(filter: GalleryFilter = GalleryFilter()): List<GalleryItem> =
        collectPages { offset, limit -> repository.pageGallery(filter, offset, limit) }

    private suspend fun allClips(filter: ClipFilter = ClipFilter()): List<ClipSummary> =
        collectPages { offset, limit -> repository.pageClips(filter, offset, limit) }

    private suspend fun <T> collectPages(fetch: suspend (Int, Int) -> PagedResult<T>): List<T> {
        val result = mutableListOf<T>()
        var offset = 0
        while (true) {
            val page = fetch(offset, LibraryRepository.DEFAULT_PAGE_SIZE)
            result += page.items
            if (!page.hasMore) break
            offset = requireNotNull(page.nextOffset)
        }
        return result
    }

    @Test
    fun identityAndFacetsAreConsistent() = runBlocking {
        val meta = repository.observeLibraryMeta().first()
        val identity = meta.identity

        assertEquals(identity, repository.identity)
        assertEquals("lib_demo_fullfold", identity.libraryId)
        assertEquals("Fullfold 演示库", identity.name)
        assertEquals(LibraryKind.DEMO, identity.kind)
        assertTrue(identity.readOnly)
        assertEquals("1", identity.version)
        assertTrue(identity.commitHash.matches(Regex("[0-9a-f]{40}")))

        assertEquals(26, meta.gallery.counts.all)
        assertEquals(6, meta.gallery.counts.inbox)
        assertEquals(3, meta.gallery.counts.archived)
        assertEquals(2, meta.gallery.counts.trashed)
        assertEquals(meta.gallery.counts.trashed, 31 - 26 - 3)

        assertEquals(7, meta.clips.counts.all)
        assertEquals(3, meta.clips.counts.inbox)
        assertEquals(2, meta.clips.counts.archived)
        assertEquals(1, meta.clips.counts.trashed)

        assertEquals(DEFAULT_CACHE_LIMIT_BYTES, meta.cacheLimitBytes)
        assertEquals(2_436_872L, meta.totalDemoContentBytes)

        val activeClips = allClips(ClipFilter(FilterSelection.Status(StatusView.ALL)))
        assertEquals(activeClips.sumOf { it.highlightCount }, meta.totalHighlightCount)

        // 文件夹与标签计数之和必须与「全部」视图一致，侧栏/筛选面板计数不得漂移。
        val gallery = allGallery()
        assertEquals(meta.gallery.counts.all, gallery.size)
        assertEquals(meta.gallery.counts.all, meta.gallery.folderCounts.values.sum())
        meta.gallery.folders.forEach { folder ->
            assertEquals(meta.gallery.folderCounts[folder.id], gallery.count { it.folderId == folder.id })
        }
        assertTrue(meta.gallery.tags.isNotEmpty())
        meta.gallery.tags.forEach { tag ->
            assertEquals(meta.gallery.tagCounts[tag], gallery.count { tag in it.tags })
        }

        val clips = allClips()
        assertEquals(meta.clips.counts.all, clips.size)
        assertEquals(meta.clips.counts.all, meta.clips.folderCounts.values.sum())
        meta.clips.folders.forEach { folder ->
            assertEquals(meta.clips.folderCounts[folder.id], clips.count { it.folderId == folder.id })
        }
        assertTrue(meta.clips.tags.isNotEmpty())
        meta.clips.tags.forEach { tag ->
            assertEquals(meta.clips.tagCounts[tag], clips.count { tag in it.tags })
        }
    }

    @Test
    fun stableIdsAndPaginationAreDeterministic() = runBlocking {
        val firstPage = repository.pageGallery(GalleryFilter(), offset = 0, limit = 6)
        assertEquals(0, firstPage.offset)
        assertEquals(6, firstPage.limit)
        assertEquals(26, firstPage.total)
        assertEquals(6, firstPage.items.size)
        assertTrue(firstPage.hasMore)
        assertEquals(6, firstPage.nextOffset)
        assertEquals(
            listOf(
                "g_cobalt_fold",
                "g_botanical",
                "g_pink_cyan",
                "g_dune_wanderer",
                "g_white_gallery",
                "g_green_glass",
            ),
            firstPage.items.map { it.id },
        )
        assertEquals(firstPage, repository.pageGallery(GalleryFilter(), offset = 0, limit = 6))

        val gallery = allGallery()
        assertEquals(26, gallery.size)
        assertEquals(gallery.size, gallery.map { it.id }.toSet().size)
        assertEquals(firstPage.items, gallery.take(6))

        // 界外页返回空列表与真实总数；非法 offset/limit 被安全归一。
        val beyond = repository.pageGallery(GalleryFilter(), offset = 100, limit = 6)
        assertTrue(beyond.items.isEmpty())
        assertEquals(26, beyond.total)
        assertFalse(beyond.hasMore)
        assertNull(beyond.nextOffset)
        val normalized = repository.pageGallery(GalleryFilter(), offset = -5, limit = 1000)
        assertEquals(0, normalized.offset)
        assertEquals(LibraryRepository.MAX_PAGE_SIZE, normalized.limit)
        assertEquals(26, normalized.items.size)

        // 剪藏按发布时间倒序、同日按 id 升序，跨页不重不漏。
        val firstClipPage = repository.pageClips(ClipFilter(), offset = 0, limit = 6)
        assertEquals(7, firstClipPage.total)
        assertEquals(6, firstClipPage.items.size)
        assertTrue(firstClipPage.hasMore)
        assertEquals(6, firstClipPage.nextOffset)
        val clips = allClips()
        assertEquals(7, clips.size)
        assertEquals(clips.size, clips.map { it.id }.toSet().size)
        assertEquals(clips.sortedWith(compareByDescending<ClipSummary> { it.publishedAt }.thenBy { it.id }), clips)
        assertEquals("clip_inbox_ink_stamp", clips.first().id)
        assertEquals("clip_waiting_camera", clips.last().id)
        assertEquals(clips.take(6), firstClipPage.items)
    }

    @Test
    fun statusFiltersMatchDesktopThreeStateAndTrashSemantics() = runBlocking {
        val inbox = allGallery(GalleryFilter(FilterSelection.Status(StatusView.INBOX)))
        val all = allGallery(GalleryFilter(FilterSelection.Status(StatusView.ALL)))
        val archive = allGallery(GalleryFilter(FilterSelection.Status(StatusView.ARCHIVE)))
        val trash = allGallery(GalleryFilter(FilterSelection.Trash))

        assertEquals(6, inbox.size)
        assertEquals(26, all.size)
        assertEquals(3, archive.size)
        assertEquals(2, trash.size)
        assertTrue(inbox.all { it.status == ItemStatus.INBOX })
        assertTrue(all.all { it.status.inAll })
        assertTrue(archive.all { it.status == ItemStatus.ARCHIVED })
        assertTrue(trash.all { it.status == ItemStatus.TRASHED })

        val trashedIds = trash.map { it.id }.toSet()
        val archivedIds = archive.map { it.id }.toSet()
        assertTrue((all.map { it.id }.toSet() intersect trashedIds).isEmpty())
        assertTrue((all.map { it.id }.toSet() intersect archivedIds).isEmpty())
        assertEquals(all.size, (inbox + all.filter { it.status == ItemStatus.NORMAL }).map { it.id }.toSet().size)

        // 新增演示样本确保三个状态视图与回收站都有内容。
        assertTrue(archivedIds.containsAll(listOf("g_tatami_morning", "g_archive_atrium", "g_archive_letterpress")))
        assertTrue(trashedIds.containsAll(listOf("g_mono_blocks", "g_trash_glass_draft")))

        // 剪藏三态同构。
        val clipInbox = allClips(ClipFilter(FilterSelection.Status(StatusView.INBOX)))
        val clipAll = allClips(ClipFilter(FilterSelection.Status(StatusView.ALL)))
        val clipArchive = allClips(ClipFilter(FilterSelection.Status(StatusView.ARCHIVE)))
        val clipTrash = allClips(ClipFilter(FilterSelection.Trash))
        assertEquals(3, clipInbox.size)
        assertEquals(7, clipAll.size)
        assertEquals(2, clipArchive.size)
        assertEquals(1, clipTrash.size)
        assertTrue(clipInbox.all { it.status == ItemStatus.INBOX })
        assertTrue(clipAll.all { it.status.inAll })
        assertTrue(clipArchive.all { it.status == ItemStatus.ARCHIVED })
        assertTrue(clipTrash.all { it.status == ItemStatus.TRASHED })
        assertEquals("clip_trash_old_note", clipTrash.single().id)
        assertEquals(listOf("clip_archive_reading_room", "clip_small_green_light"), clipArchive.map { it.id })
        assertTrue((clipAll.map { it.id }.toSet() intersect clipArchive.map { it.id }.toSet()).isEmpty())
    }

    @Test
    fun folderTagAndCacheFiltersUseActiveItemsOnly() = runBlocking {
        val meta = repository.observeLibraryMeta().first()
        val folder = DemoGalleryData.folderArchitecture
        val inFolder = allGallery(GalleryFilter(FilterSelection.Folder(folder.id)))
        assertEquals(meta.gallery.folderCounts[folder.id], inFolder.size)
        assertTrue(inFolder.isNotEmpty())
        assertTrue(inFolder.all { it.folderId == folder.id && it.status.inAll })
        assertFalse(inFolder.any { it.status == ItemStatus.ARCHIVED || it.status == ItemStatus.TRASHED })

        val tag = "建筑"
        val tagged = allGallery(GalleryFilter(FilterSelection.Tag(tag)))
        assertTrue(tagged.isNotEmpty())
        assertTrue(tagged.all { tag in it.tags && it.status.inAll })
        assertEquals(meta.gallery.tagCounts[tag], tagged.size)

        // 归档与回收站条目不参与文件夹/标签筛选。
        assertFalse(tagged.any { it.id == "g_tatami_morning" || it.id == "g_mono_blocks" })

        val clipFolder = DemoClipData.folderDigital
        val clipsInFolder = allClips(ClipFilter(FilterSelection.Folder(clipFolder.id)))
        assertEquals(meta.clips.folderCounts[clipFolder.id], clipsInFolder.size)
        assertEquals(3, clipsInFolder.size)
        assertTrue(clipsInFolder.all { it.folderId == clipFolder.id && it.status.inAll })

        val clipTag = allClips(ClipFilter(FilterSelection.Tag("整理")))
        assertEquals(meta.clips.tagCounts["整理"], clipTag.size)
        assertEquals(2, clipTag.size)
        assertTrue(clipTag.all { "整理" in it.tags })

        // 缓存状态筛选可与状态/文件夹叠加，供 M2 复用。
        val uncached = allGallery(GalleryFilter(FilterSelection.Status(StatusView.ALL), setOf(CacheState.UNCACHED)))
        assertTrue(uncached.isNotEmpty())
        assertTrue(uncached.all { it.cacheState == CacheState.UNCACHED && it.status.inAll })
        val staleInFolder = allGallery(GalleryFilter(FilterSelection.Folder(folder.id), setOf(CacheState.STALE)))
        assertTrue(staleInFolder.all { it.cacheState == CacheState.STALE && it.folderId == folder.id })
    }

    @Test
    fun cacheStatesAreCoveredAcrossBothScopes() = runBlocking {
        val gallery = buildList {
            addAll(allGallery(GalleryFilter(FilterSelection.Status(StatusView.ALL))))
            addAll(allGallery(GalleryFilter(FilterSelection.Status(StatusView.ARCHIVE))))
            addAll(allGallery(GalleryFilter(FilterSelection.Trash)))
        }
        assertEquals(setOf(CacheState.CACHED, CacheState.UNCACHED, CacheState.STALE), gallery.map { it.cacheState }.toSet())
        assertEquals(31, gallery.size)
        assertEquals(31, gallery.map { it.id }.toSet().size)

        val clips = buildList {
            addAll(allClips(ClipFilter(FilterSelection.Status(StatusView.ALL))))
            addAll(allClips(ClipFilter(FilterSelection.Status(StatusView.ARCHIVE))))
            addAll(allClips(ClipFilter(FilterSelection.Trash)))
        }
        assertEquals(setOf(CacheState.CACHED, CacheState.UNCACHED, CacheState.STALE), clips.map { it.cacheState }.toSet())
        assertEquals(10, clips.size)

        val staleClips = allClips(ClipFilter(FilterSelection.Status(StatusView.ALL), setOf(CacheState.STALE)))
        assertTrue(staleClips.all { it.cacheState == CacheState.STALE })
    }

    @Test
    fun searchMatchesOnlySyncedMetadataNotBodyOrSummary() = runBlocking {
        // 标题 / 标签 / 文件夹 / 来源 / 作者
        val titleMatch = repository.search("钴蓝", SearchScope.GALLERY)
        assertEquals(
            listOf("g_cobalt_fold", "g_cobalt_window"),
            titleMatch.gallery.map { it.id },
        )
        assertTrue(titleMatch.clips.isEmpty())

        // 标签「整理」命中两篇；另有一篇所在文件夹「空间整理」包含该词，按契约文件夹也参与检索。
        val tagMatch = repository.search("整理", SearchScope.CLIPS)
        assertEquals(
            listOf("clip_breathing_archive", "clip_digital_minus", "clip_shelf_labels"),
            tagMatch.clips.map { it.id },
        )
        assertTrue(tagMatch.gallery.isEmpty())

        val folderMatch = repository.search("数字生活", SearchScope.CLIPS)
        assertEquals(
            listOf("clip_inbox_ink_stamp", "clip_digital_minus", "clip_shelf_labels"),
            folderMatch.clips.map { it.id },
        )

        val sourceMatch = repository.search("慢速摄影", SearchScope.CLIPS)
        assertEquals(listOf("clip_waiting_camera"), sourceMatch.clips.map { it.id })

        val authorMatch = repository.search("周见山", SearchScope.CLIPS)
        assertEquals(listOf("clip_digital_minus", "clip_shelf_labels"), authorMatch.clips.map { it.id })

        val gallerySource = repository.search("合成图像", SearchScope.GALLERY)
        assertTrue(gallerySource.gallery.isNotEmpty())
        assertTrue(gallerySource.clips.isEmpty())

        // 正文、摘要、描述与批注不在检索范围。
        assertEquals(0, repository.search("没有门的储藏室", SearchScope.ALL).total)
        assertEquals(0, repository.search("可回看的线索", SearchScope.ALL).total)
        assertEquals(0, repository.search("颗粒照得发亮", SearchScope.GALLERY).total)
        assertEquals(0, repository.search("把「收纳」换成「归位」", SearchScope.CLIPS).total)

        // 归档与回收站条目不进入搜索结果。
        assertEquals(0, repository.search("只读阅览室", SearchScope.ALL).total)
        assertEquals(0, repository.search("旧笔记摘录", SearchScope.ALL).total)
        assertEquals(0, repository.search("海雾玻璃速写", SearchScope.ALL).total)

        // 范围切换与多关键词。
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
    fun clipsExposeReadOnlyAnnotationsAndMediaBlocks() = runBlocking {
        val summaries = buildList {
            addAll(allClips(ClipFilter(FilterSelection.Status(StatusView.ALL))))
            addAll(allClips(ClipFilter(FilterSelection.Status(StatusView.ARCHIVE))))
            addAll(allClips(ClipFilter(FilterSelection.Trash)))
        }
        assertEquals(10, summaries.size)
        assertEquals(summaries.map { it.id }.toSet().size, summaries.size)

        summaries.forEach { summary ->
            assertTrue(summary.highlightCount >= 1)
            val clip = repository.clip(summary.id)
            assertNotNull(clip)
            val article = requireNotNull(clip)
            assertEquals(summary.title, article.title)
            assertEquals(summary.folderId, article.folderId)
            assertEquals(summary.status, article.status)
            assertEquals(summary.cacheState, article.cacheState)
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
            assertTrue("clip ${article.id} should have 1-3 images", imageCount in 1..3)
            article.annotations.forEach { annotation ->
                assertTrue(annotation.note.isNotBlank())
                assertTrue(annotation.index in 1..article.annotations.size)
            }
        }

        assertEquals(2, summaries.first { it.id == "clip_breathing_archive" }.highlightCount)
        assertEquals(ItemStatus.TRASHED, summaries.first { it.id == "clip_trash_old_note" }.status)
    }

    @Test
    fun detailLookupsReturnNullForMissingIds() = runBlocking {
        val first = allGallery().first()
        assertEquals(first, repository.galleryItem(first.id))
        assertNull(repository.galleryItem("missing-item"))

        val trashItem = allGallery(GalleryFilter(FilterSelection.Trash)).first()
        val trashed = repository.galleryItem(trashItem.id)
        assertNotNull(trashed)
        assertEquals(ItemStatus.TRASHED, trashed?.status)

        val firstClip = allClips().first()
        assertNotNull(repository.clip(firstClip.id))
        assertNull(repository.clip("missing-clip"))

        val clipIds = allClips().map { it.id } + allClips(ClipFilter(FilterSelection.Status(StatusView.ARCHIVE))).map { it.id } +
            allClips(ClipFilter(FilterSelection.Trash)).map { it.id }
        clipIds.forEach { id -> assertNotNull(repository.clip(id)) }
        assertFalse(first.assetPath.isBlank())
    }

    @Test
    fun demoAssetsAreWebpAndMatchDeclaredBytesAndReferences() {
        val assetsDir = listOf(File("src/main/assets/demo/images"), File("app/src/main/assets/demo/images"))
            .first { it.isDirectory }
        val files = assetsDir.listFiles { file -> file.isFile }.orEmpty().associateBy { it.name }
        assertEquals(32, files.size)
        assertTrue(files.keys.all { it.endsWith(".webp") })

        // 图库条目声明的字节数、尺寸文件名与磁盘文件一致，且总和等于总资源体积。
        DemoGalleryData.items.forEach { item ->
            val name = item.assetPath.substringAfterLast('/')
            val file = files[name] ?: error("missing gallery asset: $name")
            assertEquals("byte size mismatch for $name", file.length(), item.fileSizeBytes)
            assertEquals("format mismatch for $name", "WEBP", item.format)
        }
        val galleryNames = DemoGalleryData.items.map { it.assetPath.substringAfterLast('/') }.toSet()
        assertEquals(31, galleryNames.size)
        assertEquals(2_231_828L, DemoGalleryData.items.sumOf { it.fileSizeBytes })
        // 图库条目 + 仅被剪藏引用的封面 = 全部随包素材（web_10_museum_grid.webp 仅作剪藏封面）。
        assertEquals(
            2_436_872L,
            DemoGalleryData.items.sumOf { it.fileSizeBytes } +
                files.filterKeys { it !in galleryNames }.values.sumOf { it.length() },
        )
        assertEquals(files.values.sumOf { it.length() }, 2_436_872L)

        // 剪藏正文与封面引用的全部素材均存在，且无未引用素材。
        val referenced = buildSet {
            DemoClipData.articles.forEach { article ->
                add(article.coverAsset.substringAfterLast('/'))
                article.blocks.forEach { block ->
                    when (block) {
                        is ArticleBlock.Figure -> add(block.assetPath.substringAfterLast('/'))
                        is ArticleBlock.Pair -> {
                            add(block.leftAsset.substringAfterLast('/'))
                            add(block.rightAsset.substringAfterLast('/'))
                        }
                        is ArticleBlock.Heading, is ArticleBlock.Paragraph -> Unit
                    }
                }
            }
        }
        assertTrue(referenced.isNotEmpty())
        referenced.forEach { name -> assertTrue("missing clip asset: $name", name in files) }
        assertEquals(files.keys, galleryNames + referenced)
    }
}
