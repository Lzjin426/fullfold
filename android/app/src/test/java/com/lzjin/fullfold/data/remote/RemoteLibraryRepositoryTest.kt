package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.ArticleBlock
import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ClipFilter
import com.lzjin.fullfold.data.ClipSummary
import com.lzjin.fullfold.data.FilterSelection
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.GalleryItem
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryCounts
import com.lzjin.fullfold.data.LibraryKind
import com.lzjin.fullfold.data.LibraryRepository
import com.lzjin.fullfold.data.LibraryScope
import com.lzjin.fullfold.data.MediaType
import com.lzjin.fullfold.data.PagedResult
import com.lzjin.fullfold.data.SearchScope
import com.lzjin.fullfold.data.StatusView
import com.lzjin.fullfold.data.cache.CacheBudgetPolicy
import com.lzjin.fullfold.data.cache.CatalogRecord
import com.lzjin.fullfold.data.cache.CacheKeys
import com.lzjin.fullfold.data.cache.CacheLayer
import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import uniffi.fullfold_android_ffi.FfiException

class RemoteLibraryRepositoryTest {

    private lateinit var tempDir: File
    private var now = RemoteTestFixtures.FIXED_CLOCK
    private val clock: () -> Long = { now }

    @Before
    fun setUp() {
        tempDir = Files.createTempDirectory("fullfold-b1-repo").toFile()
        now = RemoteTestFixtures.FIXED_CLOCK
    }

    @After
    fun tearDown() {
        runCatching { tempDir.deleteRecursively() }
    }

    private fun connection() = RemoteConnection(
        baseUrl = RemoteTestFixtures.BASE_URL,
        token = RemoteTestFixtures.TOKEN,
        libraryId = RemoteTestFixtures.LIBRARY_ID,
        label = "测试手机",
        connectedAtMs = 1L,
    )

    private fun storeWithConnection() = InMemoryRemoteConnectionStore(connection())

    private fun clientFor(
        session: WorkerSessionFacade,
        pairer: WorkerPairer = FakeWorkerPairer(),
    ): WorkerRemoteClient = WorkerRemoteClient(
        sessionFactory = { _, _, _ -> session },
        pairer = pairer,
        ioDispatcher = Dispatchers.Unconfined,
        clock = clock,
        tempDirProvider = { File(tempDir, "client-tmp") },
    )

    private fun repositoryFor(
        client: WorkerRemoteClient,
        store: RemoteConnectionStore,
        cacheStore: LocalCacheStore = LocalCacheStore(rootDir = null),
    ): RemoteLibraryRepository = RemoteLibraryRepository(
        workerClient = client,
        connectionStore = store,
        cacheStore = cacheStore,
        previewTempDir = File(tempDir, "preview-tmp"),
        ioDispatcher = Dispatchers.Unconfined,
        clock = clock,
    )

    @Test
    fun stateCountsMatchDefaultAllViewMetaAndPagination() = runTest {
        val fixture = CatalogFixture()
        val repo = repositoryFor(
            clientFor(fixtureSession(fixture)),
            storeWithConnection(),
            LocalCacheStore(rootDir = null),
        )
        repo.refresh()

        val state = repo.state.value
        val meta = repo.observeLibraryMeta().first()
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, state.status)
        // 目录共 120 条（图库 84 + 剪藏 36，含归档/回收站）；设置卡计数只取默认「全部」视图。
        assertEquals(120, state.itemCount)
        assertEquals(50, state.galleryCount)
        assertEquals(50, meta.gallery.counts.all)
        assertEquals(50, repo.pageGallery(GalleryFilter(), offset = 0, limit = LibraryRepository.DEFAULT_PAGE_SIZE).total)
        assertEquals(23, state.clipCount)
        assertEquals(23, meta.clips.counts.all)
        assertEquals(23, repo.pageClips(ClipFilter(), offset = 0, limit = LibraryRepository.DEFAULT_PAGE_SIZE).total)
        assertTrue(meta.gallery.counts.archived > 0)
        assertTrue(meta.gallery.counts.trashed > 0)
        assertTrue(meta.clips.counts.archived > 0)
        assertTrue(meta.clips.counts.trashed > 0)
    }

    private fun fixtureSession(fixture: CatalogFixture) = FakeWorkerSession(
        itemsProvider = { fixture.items },
        previewBytesProvider = { sha -> fixture.previewBytes[sha] },
    )

    private suspend fun collectGallery(
        repo: LibraryRepository,
        filter: GalleryFilter = GalleryFilter(),
    ): List<GalleryItem> = collectPages { offset, limit -> repo.pageGallery(filter, offset, limit) }

    private suspend fun collectClips(
        repo: LibraryRepository,
        filter: ClipFilter = ClipFilter(),
    ): List<ClipSummary> = collectPages { offset, limit -> repo.pageClips(filter, offset, limit) }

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

    private fun id(i: Int): String = RemoteTestFixtures.itemId(i)

    private fun previewUri(i: Int): String = "remote-preview://${RemoteTestFixtures.previewOf(i)!!.sha256}"

    private fun dateOf(i: Int): String =
        RemoteCatalogMapper.formatAddedAt(RemoteTestFixtures.BASE_ADDED_AT_MS + i * RemoteTestFixtures.DAY_MS)

    @Test
    fun refreshLoadsCatalog120WithDeterministicMappingAndL0Records() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)

        repo.refresh()

        val state = repo.state.value
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, state.status)
        assertFalse(state.busy)
        assertEquals(CatalogMode.CATALOG, state.catalogMode)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, state.libraryId)
        assertEquals("测试手机", state.label)
        assertEquals(120, state.itemCount)
        // 设置卡计数对齐默认「全部」视图（status.inAll，不含归档/回收站）。
        assertEquals(50, state.galleryCount)
        assertEquals(23, state.clipCount)
        assertEquals(now, state.lastSyncMs)
        assertNull(state.error)
        assertFalse(state.loadedFromCache)
        assertEquals(120, state.cacheStats?.catalogEntries)
        assertFalse(state.toString().contains(RemoteTestFixtures.TOKEN))

        // 6 页 × 20 条（offset 0..100），逐页拉全。
        assertEquals(listOf(0, 20, 40, 60, 80, 100), session.requestedOffsets)
        assertEquals(6, session.catalogCalls)

        // L0 记录：120 条、scope 由 kind 推导、首个文件夹入记录、catalog 世代按快照确定性推进。
        val records = cacheStore.catalogRecords()
        assertEquals(120, records.size)
        assertEquals(84, records.count { it.scope == LibraryScope.GALLERY })
        assertEquals(36, records.count { it.scope == LibraryScope.CLIPS })
        val rec1 = records.first { it.itemId == id(1) }
        assertEquals("image", rec1.kind)
        assertEquals("fld_alpha", rec1.folderId)
        assertEquals(ItemStatus.INBOX, rec1.status)
        assertEquals("合成条目1-image", rec1.title)
        val rec61 = records.first { it.itemId == id(61) }
        assertEquals("article", rec61.kind)
        assertEquals(LibraryScope.CLIPS, rec61.scope)
        assertEquals("fld_alpha", rec61.folderId)
        val expectedGeneration = RemoteCatalogMapper.generationFor(
            RemoteTestFixtures.LIBRARY_ID,
            MODE_CATALOG,
            fixture.items,
        )
        assertEquals(expectedGeneration, cacheStore.generation)
        assertTrue(cacheStore.generation != LocalCacheStore.DEFAULT_GENERATION)
        assertEquals(expectedGeneration, cacheStore.stats().generation)

        // 图库映射：默认「全部」= 50 条（inbox 27 + filed 23）；分页确定性。
        val allGallery = collectGallery(repo)
        val expectedActiveGalleryIds = fixture.items
            .filter { it.kind != "article" && !it.deleted && it.status != "archived" }
            .map { it.id }
        assertEquals(50, expectedActiveGalleryIds.size)
        assertEquals(expectedActiveGalleryIds, allGallery.map { it.id })
        assertEquals(50, allGallery.map { it.id }.toSet().size)

        val firstPage = repo.pageGallery(GalleryFilter(), offset = 0, limit = LibraryRepository.DEFAULT_PAGE_SIZE)
        assertEquals(0, firstPage.offset)
        assertEquals(LibraryRepository.DEFAULT_PAGE_SIZE, firstPage.limit)
        assertEquals(50, firstPage.total)
        assertEquals(expectedActiveGalleryIds.take(6), firstPage.items.map { it.id })
        assertEquals(listOf(id(1), id(2), id(4), id(7), id(8), id(10)), firstPage.items.map { it.id })
        assertEquals(firstPage, repo.pageGallery(GalleryFilter(), offset = 0, limit = LibraryRepository.DEFAULT_PAGE_SIZE))
        val beyond = repo.pageGallery(GalleryFilter(), offset = 200, limit = 6)
        assertTrue(beyond.items.isEmpty())
        assertEquals(50, beyond.total)
        assertFalse(beyond.hasMore)

        // 单条图库字段映射（image）。
        val g1 = repo.galleryItem(id(1))!!
        assertEquals("合成条目1-image", g1.title)
        assertEquals(previewUri(1), g1.assetPath)
        assertEquals(256, g1.width)
        assertEquals(192, g1.height)
        assertEquals("fld_alpha", g1.folderId)
        assertEquals("fld_alpha", g1.folderName)
        assertEquals(listOf("建筑"), g1.tags)
        assertFalse(g1.isFavorite)
        assertEquals(MediaType.IMAGE, g1.mediaType)
        assertNull(g1.durationSeconds)
        assertEquals("png", g1.format)
        assertEquals("", g1.source)
        assertEquals(dateOf(1), g1.addedAt)
        assertEquals(1_001L, g1.fileSizeBytes)
        assertEquals("", g1.description)
        assertEquals(ItemStatus.INBOX, g1.status)
        assertEquals(CacheState.UNCACHED, g1.cacheState)

        val g2 = repo.galleryItem(id(2))!!
        assertEquals("fld_beta", g2.folderId)
        assertEquals("fld_beta", g2.folderName)
        assertEquals(listOf("建筑", "蓝色"), g2.tags)
        assertEquals("webp", g2.format)
        assertEquals(ItemStatus.NORMAL, g2.status)

        // 视频（i=97）：VIDEO + jpeg 封面预览。
        val g97 = repo.galleryItem(id(97))!!
        assertEquals(MediaType.VIDEO, g97.mediaType)
        assertEquals("jpeg", g97.format)
        assertEquals(previewUri(97), g97.assetPath)
        assertEquals(ItemStatus.INBOX, g97.status)
        assertEquals("fld_alpha", g97.folderId)

        // 剪藏：36 条，按发布时间倒序、同 id 升序；默认「全部」= 23 条。
        val clips = collectClips(repo)
        val expectedActiveClips = fixture.items
            .filter { it.kind == "article" && !it.deleted && it.status != "archived" }
            .sortedWith(compareByDescending<RemoteMobileCatalogItem> { RemoteCatalogMapper.formatAddedAt(it.addedAtMs) }.thenBy { it.id })
        assertEquals(23, expectedActiveClips.size)
        assertEquals(expectedActiveClips.map { it.id }, clips.map { it.id })
        assertEquals(
            listOf(id(95), id(94), id(92), id(91), id(89), id(88)),
            clips.take(6).map { it.id },
        )
        val clip61 = repo.clip(id(61))!!
        assertEquals("合成条目61-article", clip61.title)
        assertEquals("", clip61.source)
        assertEquals("", clip61.author)
        assertEquals(dateOf(61), clip61.publishedAt)
        assertEquals("", clip61.coverAsset)
        assertEquals("fld_alpha", clip61.folderId)
        assertEquals("fld_alpha", clip61.folderName)
        assertEquals("", clip61.summary)
        assertEquals(listOf("整理"), clip61.tags)
        assertEquals(0, clip61.readingMinutes)
        assertEquals(0, clip61.highlightCount)
        assertEquals(ItemStatus.INBOX, clip61.status)
        assertEquals(CacheState.UNCACHED, clip61.cacheState)

        val summary61 = repo.pageClips(ClipFilter(), offset = 0, limit = 100).items.first { it.id == id(61) }
        assertEquals("", summary61.coverAsset)
        assertEquals(0, summary61.highlightCount)
        assertEquals(dateOf(61), summary61.publishedAt)
    }

    @Test
    fun filtersTrashFolderTagCacheStatesAndSearchMatchDemoSemantics() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()

        val meta = repo.observeLibraryMeta().first()
        assertEquals(LibraryKind.REMOTE_WORKER, meta.identity.kind)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, meta.identity.libraryId)
        assertTrue(meta.identity.readOnly)
        assertEquals(LibraryCounts(all = 50, inbox = 27, archived = 28, trashed = 6), meta.gallery.counts)
        assertEquals(LibraryCounts(all = 23, inbox = 12, archived = 11, trashed = 2), meta.clips.counts)
        assertEquals(listOf("fld_alpha", "fld_beta"), meta.gallery.folders.map { it.id })
        assertEquals(27, meta.gallery.folderCounts["fld_alpha"])
        assertEquals(23, meta.gallery.folderCounts["fld_beta"])
        assertEquals(meta.gallery.counts.all, meta.gallery.folderCounts.values.sum())
        assertEquals(0, meta.totalHighlightCount)
        assertEquals(cacheStore.policy.totalBytes, meta.cacheLimitBytes)

        // 三态 + 回收站。
        val galleryInbox = collectGallery(repo, GalleryFilter(FilterSelection.Status(StatusView.INBOX)))
        val galleryAll = collectGallery(repo, GalleryFilter(FilterSelection.Status(StatusView.ALL)))
        val galleryArchive = collectGallery(repo, GalleryFilter(FilterSelection.Status(StatusView.ARCHIVE)))
        val galleryTrash = collectGallery(repo, GalleryFilter(FilterSelection.Trash))
        assertEquals(27, galleryInbox.size)
        assertEquals(50, galleryAll.size)
        assertEquals(28, galleryArchive.size)
        assertEquals(6, galleryTrash.size)
        assertTrue(galleryInbox.all { it.status == ItemStatus.INBOX })
        assertTrue(galleryAll.all { it.status.inAll })
        assertTrue(galleryArchive.all { it.status == ItemStatus.ARCHIVED })
        assertTrue(galleryTrash.all { it.status == ItemStatus.TRASHED })
        assertEquals(setOf(id(5), id(11), id(25), id(41), id(50), id(101)), galleryTrash.map { it.id }.toSet())
        assertTrue((galleryAll.map { it.id }.toSet() intersect galleryTrash.map { it.id }.toSet()).isEmpty())
        assertTrue((galleryAll.map { it.id }.toSet() intersect galleryArchive.map { it.id }.toSet()).isEmpty())

        val clipInbox = collectClips(repo, ClipFilter(FilterSelection.Status(StatusView.INBOX)))
        val clipAll = collectClips(repo, ClipFilter(FilterSelection.Status(StatusView.ALL)))
        val clipArchive = collectClips(repo, ClipFilter(FilterSelection.Status(StatusView.ARCHIVE)))
        val clipTrash = collectClips(repo, ClipFilter(FilterSelection.Trash))
        assertEquals(12, clipInbox.size)
        assertEquals(23, clipAll.size)
        assertEquals(11, clipArchive.size)
        assertEquals(2, clipTrash.size)
        assertEquals(setOf(id(65), id(75)), clipTrash.map { it.id }.toSet())
        assertTrue(clipArchive.all { it.status == ItemStatus.ARCHIVED })

        // 文件夹 / 标签筛选只含 active 条目（archived/trashed 不参与）。
        val inAlpha = collectGallery(repo, GalleryFilter(FilterSelection.Folder("fld_alpha")))
        assertEquals(meta.gallery.folderCounts["fld_alpha"], inAlpha.size)
        assertTrue(inAlpha.isNotEmpty())
        assertTrue(inAlpha.all { it.folderId == "fld_alpha" && it.status.inAll })
        val inBeta = collectGallery(repo, GalleryFilter(FilterSelection.Folder("fld_beta")))
        assertEquals(23, inBeta.size)
        assertTrue(inBeta.all { it.folderId == "fld_beta" && it.status.inAll })
        assertTrue(inBeta.none { it.id == id(3) || it.id == id(5) })

        val tagged = collectGallery(repo, GalleryFilter(FilterSelection.Tag("建筑")))
        assertTrue(tagged.isNotEmpty())
        assertEquals(meta.gallery.tagCounts["建筑"], tagged.size)
        assertTrue(tagged.all { "建筑" in it.tags && it.status.inAll })

        val clipsInAlpha = collectClips(repo, ClipFilter(FilterSelection.Folder("fld_alpha")))
        assertEquals(12, clipsInAlpha.size)
        assertTrue(clipsInAlpha.all { it.folderId == "fld_alpha" && it.status.inAll })
        val clipsTagDigi = collectClips(repo, ClipFilter(FilterSelection.Tag("数字")))
        assertTrue(clipsTagDigi.isNotEmpty())
        assertEquals(meta.clips.tagCounts["数字"], clipsTagDigi.size)
        assertTrue(clipsTagDigi.all { "数字" in it.tags && it.status.inAll })

        // 缓存状态筛选：初始全部 UNCACHED；缓存一条后可从 CACHED 筛出。
        val uncachedBefore = collectGallery(
            repo,
            GalleryFilter(FilterSelection.Status(StatusView.ALL), setOf(CacheState.UNCACHED)),
        )
        assertEquals(50, uncachedBefore.size)
        assertTrue(uncachedBefore.all { it.cacheState == CacheState.UNCACHED })
        assertEquals(0, collectGallery(repo, GalleryFilter(FilterSelection.Status(StatusView.ALL), setOf(CacheState.CACHED))).size)

        assertArrayEquals(fixture.bytesFor(1), repo.previewBytes(id(1))!!)
        val cachedGallery = collectGallery(
            repo,
            GalleryFilter(FilterSelection.Status(StatusView.ALL), setOf(CacheState.CACHED)),
        )
        assertEquals(listOf(id(1)), cachedGallery.map { it.id })
        assertEquals(CacheState.CACHED, cachedGallery.single().cacheState)
        val mixed = repo.pageGallery(GalleryFilter(), offset = 0, limit = 100).items
        assertEquals(CacheState.CACHED, mixed.first { it.id == id(1) }.cacheState)
        assertEquals(CacheState.UNCACHED, mixed.first { it.id == id(2) }.cacheState)
        assertEquals(1, collectGallery(repo, GalleryFilter(FilterSelection.Folder("fld_alpha"), setOf(CacheState.CACHED))).size)

        // 搜索：标题 / 标签 / 文件夹 / 来源 / 作者；仅 active 条目；不搜正文/摘要。
        val blue = repo.search("蓝色", SearchScope.GALLERY)
        assertTrue(blue.clips.isEmpty())
        assertEquals(19, blue.gallery.size)
        assertTrue(blue.gallery.all { "蓝色" in it.tags && it.status.inAll })
        assertTrue(blue.gallery.none { it.id == id(6) || it.id == id(50) })

        val organize = repo.search("整理", SearchScope.CLIPS)
        assertTrue(organize.gallery.isEmpty())
        assertEquals(23, organize.clips.size)
        assertTrue(organize.clips.all { "整理" in it.tags && it.status.inAll })

        val digital = repo.search("数字", SearchScope.CLIPS)
        assertEquals(12, digital.clips.size)
        assertTrue(digital.clips.all { "数字" in it.tags && it.status.inAll })
        assertTrue(digital.clips.none { it.id == id(66) || it.id == id(65) })

        val byFolder = repo.search("fld_alpha", SearchScope.GALLERY)
        assertEquals(27, byFolder.gallery.size)
        assertTrue(byFolder.gallery.all { it.folderId == "fld_alpha" && it.status.inAll })

        val bothScopes = repo.search("fld_beta", SearchScope.ALL)
        assertEquals(23, bothScopes.gallery.size)
        assertEquals(11, bothScopes.clips.size)
        assertTrue(bothScopes.gallery.all { it.folderId == "fld_beta" })
        assertTrue(bothScopes.clips.all { it.folderId == "fld_beta" })

        // 归档/回收站条目不可检索（标题/标签都不进结果）。
        assertEquals(0, repo.search("fld_gamma", SearchScope.ALL).total)
        assertEquals(0, repo.search("合成条目3-image", SearchScope.ALL).total)
        assertEquals(0, repo.search("合成条目5-image", SearchScope.ALL).total)
        assertEquals(0, repo.search("合成条目65-article", SearchScope.ALL).total)
        assertEquals(0, repo.search("   ", SearchScope.ALL).total)
        assertEquals(0, repo.search("不存在的关键词xyz", SearchScope.ALL).total)

        val multi = repo.search("建筑 蓝色", SearchScope.GALLERY)
        assertEquals(19, multi.gallery.size)
        assertTrue(multi.gallery.all { "建筑" in it.tags && "蓝色" in it.tags })
        assertEquals(0, repo.search("蓝色", SearchScope.CLIPS).total)
        assertEquals(0, repo.search("整理", SearchScope.GALLERY).total)
        assertEquals("蓝色", repo.search(" 蓝色 ", SearchScope.GALLERY).query)
    }

    @Test
    fun previewBytesDownloadsOnceCachesInL2AndFailuresStayUncached() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()
        val tempRoot = File(tempDir, "preview-tmp")

        // 首次下载 → 写 L2，FFI 校验通过才入缓存。
        val first = repo.previewBytes(id(1))
        assertArrayEquals(fixture.bytesFor(1), first)
        assertEquals(1, session.previewCalls)
        assertEquals(fixture.item(1).preview!!.sha256, session.lastPreviewSha)
        assertEquals(fixture.item(1).preview!!.bytes, session.lastExpectedBytes)
        assertTrue(session.lastPreviewDestDir!!.startsWith(tempRoot.absolutePath))
        assertTrue(tempRoot.listFiles().orEmpty().isEmpty())

        val key1 = CacheKeys.l2Media(id(1))
        assertArrayEquals(fixture.bytesFor(1), cacheStore.get(CacheLayer.L2_MEDIA, key1))
        val meta1 = cacheStore.entryMeta(CacheLayer.L2_MEDIA, key1)!!
        assertEquals(id(1), meta1.itemId)
        assertEquals("image/png", meta1.contentType)
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(1)))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertEquals(fixture.bytesFor(1).size.toLong(), repo.state.value.cacheStats?.l2UsedBytes)
        assertEquals(CacheState.CACHED, repo.galleryItem(id(1))!!.cacheState)

        // 二次命中：不再请求 FFI。
        val second = repo.previewBytes(id(1))
        assertArrayEquals(fixture.bytesFor(1), second)
        assertEquals(1, session.previewCalls)

        // 视频预览：jpeg 类型。
        assertArrayEquals(fixture.bytesFor(97), repo.previewBytes(id(97)))
        assertEquals(2, session.previewCalls)
        assertEquals("image/jpeg", cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(97)))!!.contentType)
        assertEquals(2, repo.state.value.cacheStats?.l2Entries)

        // 无 preview 的剪藏：直接 null，不请求不写缓存。
        assertNull(repo.previewBytes(id(61)))
        assertEquals(2, session.previewCalls)
        assertEquals(CacheState.UNCACHED, cacheStore.stateOf(id(61)))
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(61))))

        // FFI 下载失败：返回 null、保持 UNCACHED、异常文案不含 token。
        val secret = "qm_LEAK_PREVIEW_TOKEN_1234567890"
        session.failPreview = { sha ->
            if (sha == fixture.item(2).preview!!.sha256) {
                FfiException.Network("preview download failed Bearer $secret $secret")
            } else {
                null
            }
        }
        assertNull(repo.previewBytes(id(2)))
        assertEquals(3, session.previewCalls)
        assertEquals(CacheState.UNCACHED, cacheStore.stateOf(id(2)))
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(2))))
        assertFalse(repo.state.value.toString().contains(secret))
        assertEquals(2, repo.state.value.cacheStats?.l2Entries)

        // 篡改字节（长度/哈希不符）：返回 null 且不写缓存。
        val sha4 = fixture.item(4).preview!!.sha256
        session.failPreview = { null }
        session.previewBytesProvider = { sha ->
            if (sha == sha4) ByteArray(20) { 1 } else fixture.previewBytes[sha]
        }
        assertNull(repo.previewBytes(id(4)))
        assertEquals(4, session.previewCalls)
        assertEquals(CacheState.UNCACHED, cacheStore.stateOf(id(4)))
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(4))))
        assertEquals(2, repo.state.value.cacheStats?.l2Entries)

        // 未知条目：null。
        assertNull(repo.previewBytes("cap_missing"))
        assertEquals(4, session.previewCalls)
    }

    @Test
    fun previewBytesHonorsSmallBudgetLruEvictionAndRedownload() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        // 缩小 L2 预算到 300 B：两个预览（148 + 168 B）无法同时容纳。
        val cacheStore = LocalCacheStore(
            rootDir = null,
            policy = CacheBudgetPolicy(
                totalBytes = 400,
                l0MaxBytes = 1_000_000,
                l1MaxBytes = 100,
                l2MaxBytes = 300,
            ),
        )
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()

        val bytes2 = repo.previewBytes(id(2))!!
        assertEquals(148, bytes2.size)
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(2)))
        assertEquals(1, session.previewCalls)

        val bytes4 = repo.previewBytes(id(4))!!
        assertEquals(168, bytes4.size)
        assertEquals(2, session.previewCalls)
        assertEquals(CacheState.UNCACHED, cacheStore.stateOf(id(2)))
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(4)))
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(2))))
        assertNotNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(4))))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertEquals(168L, repo.state.value.cacheStats?.l2UsedBytes)

        val all = repo.pageGallery(GalleryFilter(), offset = 0, limit = 100).items
        assertEquals(CacheState.UNCACHED, all.first { it.id == id(2) }.cacheState)
        assertEquals(CacheState.CACHED, all.first { it.id == id(4) }.cacheState)

        // 被淘汰条目的缓存状态变回 UNCACHED，再次读取会重新下载并反向淘汰。
        assertArrayEquals(bytes2, repo.previewBytes(id(2)))
        assertEquals(3, session.previewCalls)
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(2)))
        assertEquals(CacheState.UNCACHED, cacheStore.stateOf(id(4)))
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(4))))

        // 单对象超过所在层预算：拒绝写缓存但不崩溃，仍返回已校验字节。
        val bigBytes = ByteArray(320) { 9 }
        val bigSha = LocalCacheStore.sha256Hex(bigBytes).lowercase()
        val bigItem = RemoteTestFixtures.buildItem(
            1,
            preview = RemoteMobilePreview(bigSha, bigBytes.size.toLong(), 100, 100, "png"),
        )
        val bigSession = FakeWorkerSession(
            itemsProvider = { listOf(bigItem) },
            previewBytesProvider = { sha -> if (sha == bigSha) bigBytes else null },
        )
        val bigStore = LocalCacheStore(
            rootDir = null,
            policy = CacheBudgetPolicy(
                totalBytes = 400,
                l0MaxBytes = 1_000_000,
                l1MaxBytes = 100,
                l2MaxBytes = 300,
            ),
        )
        val bigRepo = repositoryFor(clientFor(bigSession), storeWithConnection(), bigStore)
        bigRepo.refresh()
        assertArrayEquals(bigBytes, bigRepo.previewBytes(bigItem.id))
        assertEquals(1, bigSession.previewCalls)
        assertEquals(CacheState.UNCACHED, bigStore.stateOf(bigItem.id))
        assertNull(bigStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(bigItem.id)))
        assertEquals(0, bigRepo.state.value.cacheStats?.l2Entries)
    }

    @Test
    fun treeFallbackMapsMinimalMetadata() = runTest {
        val fallbackItems = listOf(
            RemoteTestFixtures.fallbackItem("cap_t_1", "image", "旧目录图片"),
            RemoteTestFixtures.fallbackItem("cap_t_2", "article", "旧目录文章"),
            RemoteTestFixtures.fallbackItem("cap_t_3", "video", "旧目录视频"),
        )
        val session = FakeWorkerSession(
            itemsProvider = { fallbackItems },
            modeProvider = { MODE_TREE_FALLBACK },
            libraryIdProvider = { null },
        )
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)

        repo.refresh()

        val state = repo.state.value
        assertEquals(RemoteRepoStatus.CONNECTED_TREE_FALLBACK, state.status)
        assertEquals(CatalogMode.TREE_FALLBACK, state.catalogMode)
        assertEquals(3, state.itemCount)
        assertEquals(2, state.galleryCount)
        assertEquals(1, state.clipCount)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, state.libraryId)
        assertEquals(now, state.lastSyncMs)
        assertNull(state.error)
        assertEquals(listOf(0), session.requestedOffsets)

        val gallery = collectGallery(repo)
        assertEquals(listOf("cap_t_1", "cap_t_3"), gallery.map { it.id })
        val image = gallery.first { it.id == "cap_t_1" }
        assertEquals("旧目录图片", image.title)
        assertEquals("remote-item://cap_t_1", image.assetPath)
        assertEquals(0, image.width)
        assertEquals(0, image.height)
        assertEquals("", image.format)
        assertEquals("", image.folderId)
        assertEquals("", image.folderName)
        assertTrue(image.tags.isEmpty())
        assertEquals("", image.addedAt)
        assertEquals("", image.source)
        assertEquals(321L, image.fileSizeBytes)
        assertEquals(ItemStatus.NORMAL, image.status)
        assertEquals(CacheState.UNCACHED, image.cacheState)
        assertEquals(MediaType.IMAGE, image.mediaType)
        val video = gallery.first { it.id == "cap_t_3" }
        assertEquals(MediaType.VIDEO, video.mediaType)

        val clips = collectClips(repo)
        assertEquals(listOf("cap_t_2"), clips.map { it.id })
        val clip = clips.single()
        assertEquals("旧目录文章", clip.title)
        assertEquals("", clip.publishedAt)
        assertEquals("", clip.coverAsset)
        assertEquals("", clip.folderId)
        assertEquals("", clip.folderName)
        assertEquals("", clip.source)
        assertEquals("", clip.author)
        assertEquals("", clip.summary)
        assertEquals(0, clip.highlightCount)
        assertEquals(ItemStatus.NORMAL, clip.status)
        assertEquals(CacheState.UNCACHED, clip.cacheState)

        val meta = repo.observeLibraryMeta().first()
        assertEquals(LibraryCounts(all = 2, inbox = 0, archived = 0, trashed = 0), meta.gallery.counts)
        assertEquals(LibraryCounts(all = 1, inbox = 0, archived = 0, trashed = 0), meta.clips.counts)
        assertTrue(meta.gallery.folders.isEmpty())
        assertTrue(meta.gallery.tags.isEmpty())
        assertTrue(meta.clips.folders.isEmpty())

        val records = cacheStore.catalogRecords()
        assertEquals(3, records.size)
        assertEquals(2, records.count { it.scope == LibraryScope.GALLERY })
        assertEquals(1, records.count { it.scope == LibraryScope.CLIPS })
        assertEquals(setOf("image", "article", "video"), records.map { it.kind }.toSet())
        assertEquals(
            RemoteCatalogMapper.generationFor(RemoteTestFixtures.LIBRARY_ID, MODE_TREE_FALLBACK, fallbackItems),
            cacheStore.generation,
        )

        // 降级条目无预览引用：不触发 FFI 预览下载。
        assertNull(repo.previewBytes("cap_t_1"))
        assertEquals(0, session.previewCalls)
    }

    @Test
    fun networkFailureFallsBackToMemoryThenL0CacheAndEmptyWhenNoCache() = runTest {
        // A) 同实例已加载：网络失败保留内存条目（含预览元数据）并标 OFFLINE_CACHE。
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, repo.state.value.status)
        val syncedAt = repo.state.value.lastSyncMs

        val leak = "qm_LEAK_OFFLINE_TOKEN_1234567890"
        session.failCatalog = { FfiException.Network("offline Bearer $leak $leak") }
        now += 5_000
        repo.refresh()

        val offline = repo.state.value
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, offline.status)
        assertFalse(offline.busy)
        assertTrue(offline.loadedFromCache)
        assertEquals("network", offline.error?.code)
        assertFalse(offline.error?.message.orEmpty().contains(leak))
        assertFalse(offline.error?.detail.orEmpty().contains(leak))
        assertFalse(offline.toString().contains(leak))
        assertEquals(120, offline.itemCount)
        assertEquals(syncedAt, offline.lastSyncMs)
        assertEquals(50, collectGallery(repo, GalleryFilter(FilterSelection.Status(StatusView.ALL))).size)
        assertEquals(previewUri(1), repo.galleryItem(id(1))!!.assetPath)
        assertEquals(CatalogMode.CATALOG, offline.catalogMode)

        // B) 冷启动（无内存条目）：从落盘 L0 重建最小条目，离线可用。
        val cacheDir = File(tempDir, "cache-disk")
        val diskStore1 = LocalCacheStore(rootDir = cacheDir)
        val onlineSession = fixtureSession(fixture)
        val repo1 = repositoryFor(clientFor(onlineSession), storeWithConnection(), diskStore1)
        repo1.refresh()
        assertEquals(120, diskStore1.catalogRecords().size)

        val diskStore2 = LocalCacheStore(rootDir = cacheDir)
        val coldSession = FakeWorkerSession(
            itemsProvider = { fixture.items },
            failCatalog = { FfiException.Network("still offline Bearer $leak") },
        )
        val repo2 = repositoryFor(clientFor(coldSession), storeWithConnection(), diskStore2)
        // 初始化即从 L0 预热（无需先联网）。
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, repo2.state.value.status)
        assertTrue(repo2.state.value.loadedFromCache)
        assertEquals(120, repo2.state.value.itemCount)
        val cached1 = repo2.galleryItem(id(1))!!
        assertEquals("合成条目1-image", cached1.title)
        assertEquals("remote-item://${id(1)}", cached1.assetPath)
        assertEquals(0, cached1.width)
        assertEquals("", cached1.format)
        assertEquals(dateOf(1), cached1.addedAt)
        assertEquals(ItemStatus.INBOX, cached1.status)
        assertEquals("fld_alpha", cached1.folderId)
        assertEquals(50, collectGallery(repo2).size)
        assertEquals(23, collectClips(repo2).size)

        repo2.refresh()
        val offline2 = repo2.state.value
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, offline2.status)
        assertTrue(offline2.loadedFromCache)
        assertEquals("network", offline2.error?.code)
        assertEquals(120, offline2.itemCount)
        assertEquals(50, collectGallery(repo2).size)

        // C) 无 L0 缓存：刷新失败为空态 + ERROR。
        val failingSession = FakeWorkerSession(
            itemsProvider = { emptyList() },
            failCatalog = { FfiException.Network("no network") },
        )
        val emptyRepo = repositoryFor(
            clientFor(failingSession),
            storeWithConnection(),
            LocalCacheStore(rootDir = null),
        )
        assertEquals(RemoteRepoStatus.DISCONNECTED, emptyRepo.state.value.status)
        emptyRepo.refresh()
        val emptyState = emptyRepo.state.value
        assertEquals(RemoteRepoStatus.ERROR, emptyState.status)
        assertEquals("network", emptyState.error?.code)
        assertFalse(emptyState.loadedFromCache)
        assertEquals(0, emptyState.itemCount)
        assertNull(emptyState.catalogMode)
        assertEquals(0, collectGallery(emptyRepo).size)
        assertEquals(0, collectClips(emptyRepo).size)
        val emptyMeta = emptyRepo.observeLibraryMeta().first()
        assertEquals(0, emptyMeta.gallery.counts.all)
        assertEquals(0, emptyMeta.clips.counts.all)
    }

    @Test
    fun refreshUpdatesGenerationOnlyWhenCatalogChangesAndStalePreviewsRefetch() = runTest {
        val fixture = CatalogFixture()
        var currentItems = fixture.items
        val session = FakeWorkerSession(
            itemsProvider = { currentItems },
            previewBytesProvider = { sha -> fixture.previewBytes[sha] },
        )
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)

        repo.refresh()
        val gen1 = cacheStore.generation
        assertEquals(
            RemoteCatalogMapper.generationFor(RemoteTestFixtures.LIBRARY_ID, MODE_CATALOG, fixture.items),
            gen1,
        )
        val sync1 = repo.state.value.lastSyncMs
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytes(id(1))!!)
        assertEquals(1, session.previewCalls)
        assertEquals(CacheState.CACHED, repo.galleryItem(id(1))!!.cacheState)

        // 目录未变：刷新不推进世代、不使缓存失效、不重复下载。
        now += 2_000
        repo.refresh()
        assertEquals(gen1, cacheStore.generation)
        assertEquals(now, repo.state.value.lastSyncMs)
        assertTrue(now > requireNotNull(sync1))
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytes(id(1))!!)
        assertEquals(1, session.previewCalls)
        assertEquals(CacheState.CACHED, repo.galleryItem(id(1))!!.cacheState)
        assertEquals(CacheState.UNCACHED, repo.galleryItem(id(2))!!.cacheState)

        // 目录变化（条目 1 更新预览与 updatedAtMs）：世代推进、旧 L2 条目 STALE、再次读取重新下载。
        val newBytes = ByteArray(200) { 0x5A }
        val newSha = LocalCacheStore.sha256Hex(newBytes).lowercase()
        fixture.previewBytes[newSha] = newBytes
        val newPreview = RemoteMobilePreview(newSha, newBytes.size.toLong(), 320, 240, "webp")
        currentItems = fixture.items.map { item ->
            if (item.id == id(1)) {
                item.copy(preview = newPreview, updatedAtMs = item.updatedAtMs + 1_000L, bytes = 1_234L)
            } else {
                item
            }
        }
        now += 2_000
        repo.refresh()

        val gen2 = cacheStore.generation
        assertTrue(gen2 != gen1)
        assertEquals(
            RemoteCatalogMapper.generationFor(RemoteTestFixtures.LIBRARY_ID, MODE_CATALOG, currentItems),
            gen2,
        )
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, repo.state.value.status)
        assertEquals(CacheState.STALE, cacheStore.stateOf(id(1)))
        assertEquals(CacheState.STALE, repo.galleryItem(id(1))!!.cacheState)
        val allAfter = repo.pageGallery(GalleryFilter(), offset = 0, limit = 100).items
        assertEquals(CacheState.STALE, allAfter.first { it.id == id(1) }.cacheState)
        val updated = repo.galleryItem(id(1))!!
        assertEquals(320, updated.width)
        assertEquals(240, updated.height)
        assertEquals("webp", updated.format)
        assertEquals(1_234L, updated.fileSizeBytes)
        assertEquals("remote-preview://$newSha", updated.assetPath)

        assertArrayEquals(newBytes, repo.previewBytes(id(1)))
        assertEquals(2, session.previewCalls)
        assertEquals(CacheState.CACHED, repo.galleryItem(id(1))!!.cacheState)
        assertArrayEquals(newBytes, cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(1))))
        assertEquals("image/webp", cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(1)))!!.contentType)
        assertEquals(gen2, cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2Media(id(1)))!!.generation)
    }

    @Test
    fun connectAndDisconnectManageStoreStateAndIdentity() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val pairer = FakeWorkerPairer()
        val store = InMemoryRemoteConnectionStore()
        val cacheStore = LocalCacheStore(rootDir = null)
        // 预置旧库残留（L0 + L2）：换库/首次连接后必须清理，避免跨库混用。
        cacheStore.upsertCatalogRecord(
            CatalogRecord(
                itemId = "cap_stale_old_lib",
                title = "旧库残留",
                scope = LibraryScope.GALLERY,
                kind = "image",
                folderId = "",
                folderName = "",
                tags = emptyList(),
                source = "",
                author = "",
                publishedAt = "",
                mediaBytes = 1L,
                status = ItemStatus.NORMAL,
            ),
        )
        cacheStore.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("cap_stale_old_lib"), "cap_stale_old_lib", byteArrayOf(1, 2, 3))
        val repo = repositoryFor(clientFor(session, pairer), store, cacheStore)

        assertEquals(RemoteRepoStatus.DISCONNECTED, repo.state.value.status)
        assertEquals("", repo.identity.libraryId)
        assertEquals(LibraryKind.REMOTE_WORKER, repo.identity.kind)
        assertTrue(repo.identity.readOnly)

        val connected = repo.connect("http://10.0.2.2:18787/", "qp_test_valid_20261225", " 我的手机 ")
        assertTrue(connected is ConnectResult.Connected)
        val saved = store.read()!!
        assertEquals("http://10.0.2.2:18787", saved.baseUrl)
        assertEquals(RemoteTestFixtures.TOKEN, saved.token)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, saved.libraryId)
        assertEquals("我的手机", saved.label)
        assertEquals(now, saved.connectedAtMs)
        assertEquals(1, pairer.calls)
        assertEquals(RemoteTestFixtures.BASE_URL, pairer.lastBaseUrl)
        assertEquals("我的手机", pairer.lastLabel)
        // 旧库缓存已清，随后写入新库 120 条 L0 记录，无旧库残留。
        val recordsAfterConnect = cacheStore.catalogRecords()
        assertEquals(120, recordsAfterConnect.size)
        assertNull(recordsAfterConnect.firstOrNull { it.itemId == "cap_stale_old_lib" })
        assertNull(cacheStore.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media("cap_stale_old_lib")))

        val state = repo.state.value
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, state.status)
        assertFalse(state.busy)
        assertEquals(120, state.itemCount)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, state.libraryId)
        assertEquals("我的手机", state.label)
        assertNull(state.error)
        assertFalse(state.toString().contains(RemoteTestFixtures.TOKEN))
        val identity = repo.identity
        assertEquals(LibraryKind.REMOTE_WORKER, identity.kind)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, identity.libraryId)
        assertEquals("我的手机", identity.name)
        assertTrue(identity.readOnly)
        assertFalse(identity.toString().contains(RemoteTestFixtures.TOKEN))

        // 配对失败：不覆盖旧连接，状态明确报错且无 token。
        pairer.error = FfiException.Protocol("pair_used: 配对短码已被使用")
        val failed = repo.connect(RemoteTestFixtures.BASE_URL, "qp_used", "新设备")
        assertTrue(failed is ConnectResult.Failed)
        assertEquals("pair_used", (failed as ConnectResult.Failed).failure.code)
        assertEquals(saved, store.read())
        val errorState = repo.state.value
        assertEquals(RemoteRepoStatus.ERROR, errorState.status)
        assertFalse(errorState.busy)
        assertEquals("pair_used", errorState.error?.code)
        assertFalse(errorState.error?.message.orEmpty().contains(RemoteTestFixtures.TOKEN))
        assertFalse(errorState.error?.detail.orEmpty().contains(RemoteTestFixtures.TOKEN))
        assertFalse(errorState.toString().contains(RemoteTestFixtures.TOKEN))

        // 断开：清理存储、关闭会话、清空内存条目与身份。
        repo.disconnect()
        assertNull(store.read())
        assertTrue(session.cancelCalls >= 1)
        assertTrue(session.closeCalls >= 1)
        val disconnected = repo.state.value
        assertEquals(RemoteRepoStatus.DISCONNECTED, disconnected.status)
        assertFalse(disconnected.busy)
        assertNull(disconnected.libraryId)
        assertNull(disconnected.error)
        assertEquals(0, disconnected.itemCount)
        assertEquals(0, collectGallery(repo).size)
        assertEquals(0, collectClips(repo).size)
        assertEquals("", repo.identity.libraryId)

        // 断开后 refresh 保持未连接。
        repo.refresh()
        assertEquals(RemoteRepoStatus.DISCONNECTED, repo.state.value.status)
        assertEquals(0, repo.state.value.itemCount)
    }

    @Test
    fun clipReturnsMetadataPlaceholderAndDetailLookupsHandleMissingIds() = runTest {
        val fixture = CatalogFixture()
        val repo = repositoryFor(
            clientFor(fixtureSession(fixture)),
            storeWithConnection(),
            LocalCacheStore(rootDir = null),
        )
        repo.refresh()

        val clip = repo.clip(id(61))!!
        assertEquals(id(61), clip.id)
        assertEquals("合成条目61-article", clip.title)
        assertEquals("", clip.source)
        assertEquals("", clip.author)
        assertEquals(dateOf(61), clip.publishedAt)
        assertEquals("", clip.coverAsset)
        assertEquals("fld_alpha", clip.folderId)
        assertEquals("fld_alpha", clip.folderName)
        assertEquals("", clip.summary)
        assertEquals(listOf("整理"), clip.tags)
        assertEquals(0, clip.readingMinutes)
        assertEquals(0, clip.highlightCount)
        assertTrue(clip.annotations.isEmpty())
        assertEquals(1, clip.blocks.size)
        val block = clip.blocks.single()
        assertTrue(block is ArticleBlock.Paragraph)
        val runs = (block as ArticleBlock.Paragraph).runs
        assertEquals(1, runs.size)
        assertEquals(RemoteLibraryRepository.CLIP_BODY_NOT_AVAILABLE, runs.single().text)
        assertNull(runs.single().tone)
        assertNull(runs.single().annotationIndex)
        assertEquals(ItemStatus.INBOX, clip.status)
        assertEquals(CacheState.UNCACHED, clip.cacheState)

        // 归档 / 回收站剪藏仍可按 id 读取元数据占位（回收站只读）。
        assertEquals(ItemStatus.ARCHIVED, repo.clip(id(63))!!.status)
        val trashed = repo.clip(id(65))!!
        assertEquals(ItemStatus.TRASHED, trashed.status)
        assertEquals(RemoteLibraryRepository.CLIP_BODY_NOT_AVAILABLE, ((trashed.blocks.single() as ArticleBlock.Paragraph).runs.single()).text)

        // 未知 / 跨类型 id。
        assertNull(repo.clip("cap_missing"))
        assertNull(repo.clip(id(1)))
        assertNull(repo.galleryItem(id(61)))
        assertNull(repo.galleryItem("cap_missing"))
        assertEquals(ItemStatus.TRASHED, repo.galleryItem(id(5))!!.status)

        // 预览入缓存后详情 cacheState 跟随 LocalCacheStore。
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytes(id(1))!!)
        assertEquals(CacheState.CACHED, repo.galleryItem(id(1))!!.cacheState)
        assertEquals(CacheState.UNCACHED, repo.galleryItem(id(2))!!.cacheState)
    }

    @Test
    fun previewBytesByUriResolvesPreviewAndItemUrisAndHandlesInvalidInputs() = runTest {
        val fixture = CatalogFixture()
        val session = fixtureSession(fixture)
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()

        // remote-preview://<sha256> → 按 itemMetas 映射到 itemId → 下载一次并写 L2/更新状态统计。
        val bytes1 = repo.previewBytesByUri(previewUri(1))
        assertArrayEquals(fixture.bytesFor(1), bytes1)
        assertEquals(1, session.previewCalls)
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(1)))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertEquals(fixture.bytesFor(1).size.toLong(), repo.state.value.cacheStats?.l2UsedBytes)

        // L2 命中：preview URI（含大小写不敏感 sha）与 item URI 均不再请求预览。
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytesByUri(previewUri(1))!!)
        val upperSha = fixture.item(1).preview!!.sha256.uppercase()
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytesByUri("remote-preview://$upperSha")!!)
        assertArrayEquals(fixture.bytesFor(1), repo.previewBytesByUri("remote-item://${id(1)}")!!)
        assertEquals(1, session.previewCalls)

        // remote-item://<id> 未缓存：走既有 previewBytes 下载并写 L2。
        assertArrayEquals(fixture.bytesFor(2), repo.previewBytesByUri("remote-item://${id(2)}")!!)
        assertEquals(2, session.previewCalls)
        assertEquals(CacheState.CACHED, cacheStore.stateOf(id(2)))
        assertEquals(2, repo.state.value.cacheStats?.l2Entries)

        // 空/畸形/未知/无预览/非远端 URI：一律 null，不抛、不额外请求。
        assertNull(repo.previewBytesByUri(""))
        assertNull(repo.previewBytesByUri("remote-preview://"))
        assertNull(repo.previewBytesByUri("remote-preview://deadbeef"))
        assertNull(repo.previewBytesByUri("remote-preview://${"0".repeat(64)}"))
        assertNull(repo.previewBytesByUri("remote-item://"))
        assertNull(repo.previewBytesByUri("remote-item://   "))
        assertNull(repo.previewBytesByUri("remote-item://cap_missing"))
        assertNull(repo.previewBytesByUri("remote-item://${id(61)}"))
        assertNull(repo.previewBytesByUri("https://example.invalid/preview.png"))
        assertNull(repo.previewBytesByUri("demo://image.png"))
        assertEquals(2, session.previewCalls)
    }

    @Test
    fun previewBytesByUriSupportsOfflineColdStartFromCachedL2() = runTest {
        val fixture = CatalogFixture()
        val cacheDir = File(tempDir, "uri-disk-cache")
        val diskStore = LocalCacheStore(rootDir = cacheDir)
        val online = repositoryFor(clientFor(fixtureSession(fixture)), storeWithConnection(), diskStore)
        online.refresh()
        assertArrayEquals(fixture.bytesFor(1), online.previewBytesByUri(previewUri(1))!!)
        assertEquals(1, diskStore.stats().l2Entries)

        // 冷启动离线：L0 重建条目为 remote-item://<id>，itemMetas 为空；已缓存的 L2 仍可按 item URI 读取。
        val offlineStore = LocalCacheStore(rootDir = cacheDir)
        val offlineSession = FakeWorkerSession(
            itemsProvider = { fixture.items },
            failCatalog = { FfiException.Network("offline") },
        )
        val offline = repositoryFor(clientFor(offlineSession), storeWithConnection(), offlineStore)
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, offline.state.value.status)
        val rebuilt = offline.galleryItem(id(1))!!
        assertEquals("remote-item://${id(1)}", rebuilt.assetPath)
        assertEquals(CacheState.CACHED, rebuilt.cacheState)
        assertArrayEquals(fixture.bytesFor(1), offline.previewBytesByUri(rebuilt.assetPath)!!)
        assertEquals(0, offlineSession.previewCalls)

        // 未缓存条目离线且无 preview 元数据：null，不发起请求、不抛。
        assertNull(offline.previewBytesByUri("remote-item://${id(2)}"))
        assertEquals(0, offlineSession.previewCalls)
        // 无 itemMetas 时 sha 形式无法映射：null；未知/畸形同样 null。
        assertNull(offline.previewBytesByUri(previewUri(1)))
        assertNull(offline.previewBytesByUri("remote-item://unknown"))
        assertNull(offline.previewBytesByUri("garbage"))
    }

    private fun contentSession(fixture: CatalogFixture) = FakeWorkerSession(
        itemsProvider = { fixture.items },
        previewBytesProvider = { sha -> fixture.previewBytes[sha] },
        contentProvider = { itemId ->
            fixture.items.firstOrNull { it.id == itemId }?.let { item ->
                RemoteTestFixtures.itemContent(item.id, item.title)
            }
        },
        itemFileProvider = { itemId, relativePath ->
            if (relativePath == "files/inline/hero.png") RemoteTestFixtures.heroBytes(itemId) else null
        },
    )

    @Test
    fun clipLoadsContentOnDemandCachesL1AndStaysOfflineReadable() = runTest {
        val fixture = CatalogFixture()
        val cacheDir = File(tempDir, "c2b-content-cache")
        val cacheStore = LocalCacheStore(rootDir = cacheDir)
        val session = contentSession(fixture)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()
        assertEquals(0, session.contentCalls)

        val title = fixture.item(61).title
        val article = repo.clip(id(61))!!
        assertEquals(id(61), article.id)
        assertEquals(title, article.title)
        assertEquals(CacheState.CACHED, article.cacheState)
        assertEquals(1, session.contentCalls)
        assertEquals(id(61), session.lastContentItemId)

        val firstParagraph = article.blocks.first() as ArticleBlock.Paragraph
        assertTrue(firstParagraph.runs.single().text.contains(id(61)))
        val figure = article.blocks.filterIsInstance<ArticleBlock.Figure>().single()
        assertEquals("remote-item-file://${id(61)}/files/inline/hero.png", figure.assetPath)
        assertEquals("配图", figure.caption)
        val heading = article.blocks.filterIsInstance<ArticleBlock.Heading>().single()
        assertEquals("第一节 · 小节", heading.text)
        assertTrue(article.blocks.none { it is ArticleBlock.Heading && it.text == title })

        val expectedBytes = RemoteTestFixtures.contentMd(id(61), title).toByteArray(Charsets.UTF_8)
        val meta = cacheStore.entryMeta(CacheLayer.L1_METADATA, CacheKeys.l1Metadata(id(61)))!!
        assertEquals(CacheLayer.L1_METADATA, meta.layer)
        assertEquals("text/markdown", meta.contentType)
        assertEquals(id(61), meta.itemId)
        assertEquals(expectedBytes.size.toLong(), meta.bytes)
        assertEquals(LocalCacheStore.sha256Hex(expectedBytes).lowercase(), meta.sha256.lowercase())
        val state = repo.state.value
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, state.status)
        assertEquals(1, state.cacheStats?.l1Entries)
        assertEquals(expectedBytes.size.toLong(), state.cacheStats?.l1UsedBytes)
        assertEquals(50, state.galleryCount)
        assertEquals(23, state.clipCount)

        // 二次读取命中 L1，不再请求网络。
        val again = repo.clip(id(61))!!
        assertEquals(1, session.contentCalls)
        assertEquals(article.blocks, again.blocks)

        // 离线冷启动：同一磁盘缓存下已缓存 L1 正文直接可读，不发起请求。
        val offlineStore = LocalCacheStore(rootDir = cacheDir)
        val offlineSession = FakeWorkerSession(
            itemsProvider = { fixture.items },
            failCatalog = { FfiException.Network("offline") },
        )
        val offline = repositoryFor(clientFor(offlineSession), storeWithConnection(), offlineStore)
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, offline.state.value.status)
        val offlineArticle = offline.clip(id(61))!!
        assertEquals(0, offlineSession.contentCalls)
        assertEquals(article.blocks, offlineArticle.blocks)
        assertEquals(CacheState.CACHED, offlineArticle.cacheState)
    }

    @Test
    fun clipKeepsPlaceholderOnContentFailureTamperAndTreeFallback() = runTest {
        val fixture = CatalogFixture()
        val failing = FakeWorkerSession(
            itemsProvider = { fixture.items },
            failContent = { FfiException.Network("content fetch failed qm_LEAK1234567890abcdef") },
        )
        val cacheStore = LocalCacheStore(rootDir = null)
        val repo = repositoryFor(clientFor(failing), storeWithConnection(), cacheStore)
        repo.refresh()
        val placeholder = repo.clip(id(61))!!
        assertEquals(1, failing.contentCalls)
        assertEquals(
            RemoteLibraryRepository.CLIP_BODY_NOT_AVAILABLE,
            (placeholder.blocks.single() as ArticleBlock.Paragraph).runs.single().text,
        )
        assertEquals(CacheState.UNCACHED, placeholder.cacheState)
        assertNull(cacheStore.entryMeta(CacheLayer.L1_METADATA, CacheKeys.l1Metadata(id(61))))
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, repo.state.value.status)
        assertEquals(0, repo.state.value.cacheStats?.l1Entries)

        // 内容校验失败（contentSha256 不符）：拒绝写 L1，保持占位。
        val tampered = FakeWorkerSession(
            itemsProvider = { fixture.items },
            contentProvider = { itemId ->
                val title = fixture.items.first { it.id == itemId }.title
                RemoteTestFixtures.itemContent(itemId, title).copy(contentSha256 = "0".repeat(64))
            },
        )
        val tamperedStore = LocalCacheStore(rootDir = null)
        val tamperedRepo = repositoryFor(clientFor(tampered), storeWithConnection(), tamperedStore)
        tamperedRepo.refresh()
        val tamperedClip = tamperedRepo.clip(id(61))!!
        assertEquals(
            RemoteLibraryRepository.CLIP_BODY_NOT_AVAILABLE,
            (tamperedClip.blocks.single() as ArticleBlock.Paragraph).runs.single().text,
        )
        assertEquals(1, tampered.contentCalls)
        assertEquals(0, tamperedRepo.state.value.cacheStats?.l1Entries)

        // 旧 Worker tree_fallback：保持占位，不发起正文请求。
        val fallbackSession = FakeWorkerSession(
            itemsProvider = { listOf(RemoteTestFixtures.fallbackItem(id(61), "article", "旧库剪藏")) },
            modeProvider = { MODE_TREE_FALLBACK },
            contentProvider = { itemId -> RemoteTestFixtures.itemContent(itemId, "旧库剪藏") },
        )
        val fallbackRepo = repositoryFor(
            clientFor(fallbackSession),
            storeWithConnection(),
            LocalCacheStore(rootDir = null),
        )
        fallbackRepo.refresh()
        val fallbackClip = fallbackRepo.clip(id(61))!!
        assertEquals(0, fallbackSession.contentCalls)
        assertEquals(
            RemoteLibraryRepository.CLIP_BODY_NOT_AVAILABLE,
            (fallbackClip.blocks.single() as ArticleBlock.Paragraph).runs.single().text,
        )
    }

    @Test
    fun clipReturnsParsedContentEvenWhenL1BudgetRejectsWrite() = runTest {
        val fixture = CatalogFixture()
        val session = contentSession(fixture)
        val tiny = LocalCacheStore(
            rootDir = null,
            policy = CacheBudgetPolicy(
                totalBytes = 8L,
                l0MaxBytes = 1024L,
                l1MaxBytes = 4L,
                l2MaxBytes = 4L,
            ),
        )
        val repo = repositoryFor(clientFor(session), storeWithConnection(), tiny)
        repo.refresh()
        val article = repo.clip(id(61))!!
        assertEquals(1, session.contentCalls)
        assertTrue(article.blocks.any { it is ArticleBlock.Figure })
        assertTrue(article.blocks.any { it is ArticleBlock.Heading })
        assertNull(tiny.entryMeta(CacheLayer.L1_METADATA, CacheKeys.l1Metadata(id(61))))
        assertEquals(0, repo.state.value.cacheStats?.l1Entries)

        // L1 未写入：再次读取重新请求并仍返回相同块。
        val again = repo.clip(id(61))!!
        assertEquals(2, session.contentCalls)
        assertEquals(article.blocks, again.blocks)
    }

    @Test
    fun itemFileBytesCachesL2HitsFailuresVerifiedAndCleansTempFiles() = runTest {
        val fixture = CatalogFixture()
        val cacheDir = File(tempDir, "c2b-file-cache")
        val cacheStore = LocalCacheStore(rootDir = cacheDir)
        val session = contentSession(fixture)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()

        // 先写入 L1 正文：stateOf(itemId)=CACHED，但不应误当 L2 图片命中。
        repo.clip(id(61))
        assertEquals(1, session.contentCalls)

        val hero = RemoteTestFixtures.heroBytes(id(61))
        val uri = RemoteAssetUri.itemFileUri(id(61), "files/inline/hero.png")
        assertArrayEquals(hero, repo.previewBytesByUri(uri)!!)
        assertEquals(1, session.itemFileCalls)
        assertEquals(id(61), session.lastItemFileItemId)
        assertEquals("files/inline/hero.png", session.lastItemFileRelativePath)
        val previewRoot = File(tempDir, "preview-tmp")
        assertTrue(session.lastItemFileDestDir!!.startsWith(previewRoot.absolutePath))

        val l2Key = CacheKeys.l2ItemFile(id(61), "files/inline/hero.png")
        assertEquals("l2/media/file:${id(61)}:files/inline/hero.png", l2Key)
        val meta = cacheStore.entryMeta(CacheLayer.L2_MEDIA, l2Key)!!
        assertEquals("image/png", meta.contentType)
        assertEquals(id(61), meta.itemId)
        assertEquals(hero.size.toLong(), meta.bytes)
        assertEquals(LocalCacheStore.sha256Hex(hero).lowercase(), meta.sha256.lowercase())
        val stats = repo.state.value.cacheStats!!
        assertEquals(1, stats.l2Entries)
        assertEquals(hero.size.toLong(), stats.l2UsedBytes)
        assertTrue(previewRoot.listFiles().orEmpty().isEmpty())

        // L2 命中：不再下载，临时目录保持干净。
        assertArrayEquals(hero, repo.previewBytesByUri(uri)!!)
        assertEquals(1, session.itemFileCalls)
        assertTrue(previewRoot.listFiles().orEmpty().isEmpty())

        // 下载失败（NotFound）：null、不写缓存、清理临时目录。
        val missingUri = RemoteAssetUri.itemFileUri(id(61), "files/inline/missing.png")
        assertNull(repo.previewBytesByUri(missingUri))
        assertEquals(2, session.itemFileCalls)
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2ItemFile(id(61), "files/inline/missing.png")))
        assertTrue(previewRoot.listFiles().orEmpty().isEmpty())

        // FFI verified=false：拒绝写入 L2。
        session.verifiedProvider = { false }
        session.itemFileProvider = { _, path ->
            when (path) {
                "files/inline/hero.png" -> hero
                "files/inline/bad.png" -> ByteArray(20) { 7 }
                else -> null
            }
        }
        val badUri = RemoteAssetUri.itemFileUri(id(61), "files/inline/bad.png")
        assertNull(repo.previewBytesByUri(badUri))
        assertNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, CacheKeys.l2ItemFile(id(61), "files/inline/bad.png")))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertTrue(previewRoot.listFiles().orEmpty().isEmpty())
        session.verifiedProvider = { true }

        // 畸形/越界 URI：直接 null，不触碰 FFI。
        val callsBefore = session.itemFileCalls
        assertNull(repo.previewBytesByUri("remote-item-file://"))
        assertNull(repo.previewBytesByUri("remote-item-file://${id(61)}/../secret.png"))
        assertNull(repo.previewBytesByUri("remote-item-file://${id(61)}/other/a.png"))
        assertNull(repo.previewBytesByUri("remote-item-file://${id(61)}/files/../a.png"))
        assertEquals(callsBefore, session.itemFileCalls)

        // 离线冷启动：已缓存 L2 图片与 L1 正文均可读且不发起请求。
        val offlineStore = LocalCacheStore(rootDir = cacheDir)
        val offlineSession = FakeWorkerSession(
            itemsProvider = { fixture.items },
            failCatalog = { FfiException.Network("offline") },
        )
        val offline = repositoryFor(clientFor(offlineSession), storeWithConnection(), offlineStore)
        assertEquals(RemoteRepoStatus.OFFLINE_CACHE, offline.state.value.status)
        assertArrayEquals(hero, offline.previewBytesByUri(uri)!!)
        assertEquals(0, offlineSession.itemFileCalls)
        val offlineClip = offline.clip(id(61))!!
        assertEquals(0, offlineSession.contentCalls)
        assertTrue(offlineClip.blocks.any { it is ArticleBlock.Figure })
    }

    private fun perfItem(i: Int): RemoteMobileCatalogItem {
        val article = i > 5_000
        val kind = if (article) "article" else "image"
        val addedAtMs = RemoteTestFixtures.BASE_ADDED_AT_MS + i * 60_000L
        return RemoteMobileCatalogItem(
            id = "cap_perf_%06d".format(i),
            kind = kind,
            title = "万级条目$i-$kind",
            folders = listOf("fld_${i % 7}"),
            tags = listOf("批次${i % 5}", if (article) "文章" else "图片"),
            status = when (i % 4) {
                0 -> "archived"
                1 -> "inbox"
                else -> "filed"
            },
            deleted = i % 53 == 0,
            addedAtMs = addedAtMs,
            updatedAtMs = addedAtMs,
            bytes = 500L + i,
            sha256 = null,
            contentSha256 = null,
            preview = if (article) {
                null
            } else {
                RemoteMobilePreview(
                    sha256 = LocalCacheStore.sha256Hex("perf-$i".toByteArray()).lowercase(),
                    bytes = 512L,
                    w = 512,
                    h = 384,
                    format = "jpeg",
                )
            },
        )
    }

    private fun perfId(i: Int): String = "cap_perf_%06d".format(i)

    @Test
    fun tenThousandCatalogLoadsBatchPersistsSortsAndSearches() = runTest {
        val items = (1..10_000).map(::perfItem)
        val session = FakeWorkerSession(itemsProvider = { items })
        val cacheDir = File(tempDir, "perf10k-cache")
        val cacheStore = LocalCacheStore(rootDir = cacheDir)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)

        repo.refresh()

        val state = repo.state.value
        val activeImages = items.filter { it.kind == "image" && !it.deleted && it.status != "archived" }
        val activeArticles = items.filter { it.kind == "article" && !it.deleted && it.status != "archived" }
        assertEquals(RemoteRepoStatus.CONNECTED_CATALOG, state.status)
        assertEquals(CatalogMode.CATALOG, state.catalogMode)
        assertFalse(state.busy)
        assertNull(state.error)
        assertEquals(10_000, state.itemCount)
        assertEquals(activeImages.size, state.galleryCount)
        assertEquals(activeArticles.size, state.clipCount)
        assertEquals(10_000, state.cacheStats?.catalogEntries)
        assertEquals(500, session.catalogCalls)
        assertEquals((0 until 500).map { it * 20 }, session.requestedOffsets)

        // 一次批量落盘 + 一次世代落盘，避免 10k × 每次全量重写索引的 O(n²) 磁盘/序列化。
        assertEquals(2, cacheStore.persistWrites)
        val records = cacheStore.catalogRecords()
        assertEquals(10_000, records.size)
        assertEquals(items.map { it.id }.toSet(), records.map { it.itemId }.toSet())
        assertEquals(
            RemoteCatalogMapper.generationFor(RemoteTestFixtures.LIBRARY_ID, MODE_CATALOG, items),
            cacheStore.generation,
        )
        assertTrue(records.first { it.itemId == perfId(1) }.let { it.kind == "image" && it.folderId == "fld_1" })
        assertTrue(records.first { it.itemId == perfId(9_999) }.let { it.kind == "article" && it.scope == LibraryScope.CLIPS })

        // 图库 5000 条：映射结果、顺序与分页。
        val allGallery = collectPages { offset, limit ->
            repo.pageGallery(GalleryFilter(), offset, limit.coerceAtMost(LibraryRepository.MAX_PAGE_SIZE))
        }
        assertEquals(activeImages.map { it.id }, allGallery.map { it.id })
        val firstGallery = allGallery.first()
        assertEquals("万级条目1-image", firstGallery.title)
        assertEquals("remote-preview://${perfItem(1).preview!!.sha256}", firstGallery.assetPath)
        assertEquals(512, firstGallery.width)
        assertEquals(384, firstGallery.height)
        assertEquals("jpeg", firstGallery.format)
        assertEquals("fld_1", firstGallery.folderId)
        assertEquals(ItemStatus.INBOX, firstGallery.status)

        // 剪藏 5000 条：按发布时间倒序、同时间按 id 升序。
        val allClips = collectPages { offset, limit ->
            repo.pageClips(ClipFilter(), offset, limit.coerceAtMost(LibraryRepository.MAX_PAGE_SIZE))
        }
        val expectedClips = activeArticles.sortedWith(
            compareByDescending<RemoteMobileCatalogItem> { RemoteCatalogMapper.formatAddedAt(it.addedAtMs) }
                .thenBy { it.id },
        )
        assertEquals(expectedClips.map { it.id }, allClips.map { it.id })
        assertEquals(activeArticles.size, allClips.size)

        // 搜索基于完整 10k 元数据。
        val clipHits = repo.search("文章 批次3", SearchScope.CLIPS)
        assertTrue(clipHits.gallery.isEmpty())
        val expectedClipHits = expectedClips.filter { "批次3" in it.tags }
        assertEquals(expectedClipHits.map { it.id }, clipHits.clips.map { it.id })
        val allHits = repo.search("图片 批次2", SearchScope.ALL)
        assertEquals(
            activeImages.filter { it.tags.contains("批次2") }.map { it.id },
            allHits.gallery.map { it.id },
        )
        assertTrue(allHits.clips.isEmpty())
    }

    @Test
    fun itemFileL2RespectsSmallBudgetLruEvictionAndRefetches() = runTest {
        val fixture = CatalogFixture()
        val session = FakeWorkerSession(
            itemsProvider = { fixture.items },
            itemFileProvider = { _, path ->
                when (path) {
                    "files/inline/a.png" -> ByteArray(60) { 1 }
                    "files/inline/b.png" -> ByteArray(60) { 2 }
                    else -> null
                }
            },
        )
        val policy = CacheBudgetPolicy(
            totalBytes = 100L,
            l0MaxBytes = 4096L,
            l1MaxBytes = 10L,
            l2MaxBytes = 90L,
        )
        val cacheStore = LocalCacheStore(rootDir = null, policy = policy)
        val repo = repositoryFor(clientFor(session), storeWithConnection(), cacheStore)
        repo.refresh()
        val uriA = RemoteAssetUri.itemFileUri(id(61), "files/inline/a.png")
        val uriB = RemoteAssetUri.itemFileUri(id(61), "files/inline/b.png")
        val keyA = CacheKeys.l2ItemFile(id(61), "files/inline/a.png")
        val keyB = CacheKeys.l2ItemFile(id(61), "files/inline/b.png")

        assertArrayEquals(ByteArray(60) { 1 }, repo.previewBytesByUri(uriA)!!)
        assertEquals(1, session.itemFileCalls)
        assertNotNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, keyA))
        assertEquals(60L, repo.state.value.cacheStats?.l2UsedBytes)

        // 第二张写入触发 L2 LRU 淘汰 A。
        assertArrayEquals(ByteArray(60) { 2 }, repo.previewBytesByUri(uriB)!!)
        assertEquals(2, session.itemFileCalls)
        assertNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, keyA))
        assertNotNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, keyB))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertEquals(60L, repo.state.value.cacheStats?.l2UsedBytes)

        // A 再读需重新下载并反向淘汰 B。
        assertArrayEquals(ByteArray(60) { 1 }, repo.previewBytesByUri(uriA)!!)
        assertEquals(3, session.itemFileCalls)
        assertNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, keyB))
        assertNotNull(cacheStore.entryMeta(CacheLayer.L2_MEDIA, keyA))
        assertEquals(1, repo.state.value.cacheStats?.l2Entries)
        assertEquals(60L, repo.state.value.cacheStats?.l2UsedBytes)
    }
}
