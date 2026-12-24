package com.lzjin.fullfold.data.cache

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.DEFAULT_CACHE_LIMIT_BYTES
import com.lzjin.fullfold.data.DemoClipData
import com.lzjin.fullfold.data.DemoGalleryData
import com.lzjin.fullfold.data.DemoLibraryRepository
import com.lzjin.fullfold.data.GalleryFilter
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class DemoCacheSeedTest {

    private lateinit var tempDir: File

    @Before
    fun setUp() {
        tempDir = Files.createTempDirectory("fullfold-demo-cache").toFile()
    }

    private fun newStore(dir: File = tempDir) = LocalCacheStore(rootDir = dir)

    @Test
    fun seedStatsAndDerivedStatesMatchDemoData() {
        val repo = DemoCacheRepository(newStore())
        val stats = repo.stats.value

        assertEquals(41, stats.catalogEntries)
        assertEquals(8, stats.l1Entries)
        assertEquals(25, stats.l2Entries)
        assertEquals(27, stats.cachedCount)
        assertEquals(8, stats.uncachedCount)
        assertEquals(6, stats.staleCount)
        assertEquals(DEFAULT_CACHE_LIMIT_BYTES, stats.totalLimitBytes)
        assertEquals(128L * 1024L * 1024L, stats.l1MaxBytes)
        assertEquals(DEFAULT_CACHE_LIMIT_BYTES - 128L * 1024L * 1024L, stats.l2MaxBytes)
        assertEquals(stats.l1UsedBytes + stats.l2UsedBytes, stats.totalUsedBytes)
        assertTrue(stats.totalUsedBytes in 1_000_000L until DEFAULT_CACHE_LIMIT_BYTES)
        assertTrue(stats.l0UsedBytes in 1L until stats.l0MaxBytes)
        assertTrue(stats.l1UsedBytes in 1L until stats.l1MaxBytes)

        val expectedL2 = DemoGalleryData.items
            .filter { it.cacheState != CacheState.UNCACHED }
            .sumOf { it.fileSizeBytes }
        assertEquals(expectedL2, stats.l2UsedBytes)

        // 推导状态与演示数据逐条一致。
        DemoGalleryData.items.forEach { item ->
            assertEquals(item.id, item.cacheState, repo.stateOf(item.id))
        }
        DemoClipData.articles.forEach { article ->
            assertEquals(article.id, article.cacheState, repo.stateOf(article.id))
        }
        val seededIds = DemoGalleryData.items.map { it.id } + DemoClipData.articles.map { it.id }
        val states = repo.statesFor(seededIds)
        assertEquals(41, states.size)
        assertEquals(27, states.values.count { it == CacheState.CACHED })
        assertEquals(8, states.values.count { it == CacheState.UNCACHED })
        assertEquals(6, states.values.count { it == CacheState.STALE })
    }

    @Test
    fun catalogSupportsMetadataQueryAndPersistsAcrossRestart() {
        val repo = DemoCacheRepository(newStore())
        val firstStats = repo.stats.value
        val cobalt = repo.catalogRecord("g_cobalt_fold")!!
        assertEquals(LibraryScope.GALLERY, cobalt.scope)
        assertEquals(ItemStatus.INBOX, cobalt.status)
        val cobaltMatches = repo.queryCatalog(text = "钴蓝").map { it.itemId }
        assertTrue("g_cobalt_fold" in cobaltMatches)
        assertTrue("g_cobalt_window" in cobaltMatches)
        assertEquals(10, repo.queryCatalog(scope = LibraryScope.CLIPS).size)
        assertTrue(repo.catalogRecord("clip_breathing_archive")!!.tags.contains("空间"))
        assertTrue(repo.queryCatalog(tag = "空间").any { it.itemId == "clip_breathing_archive" })

        // 重启读回同一统计/状态，不重复播种。
        val reopened = DemoCacheRepository(newStore())
        assertEquals(firstStats, reopened.stats.value)
        assertEquals(CacheState.CACHED, reopened.stateOf("g_botanical"))
        assertEquals(CacheState.UNCACHED, reopened.stateOf("g_cobalt_fold"))
        assertEquals(CacheState.STALE, reopened.stateOf("g_white_gallery"))
        assertEquals(CacheState.CACHED, reopened.stateOf("clip_breathing_archive"))
        assertEquals(CacheState.UNCACHED, reopened.stateOf("clip_digital_minus"))
        assertEquals(CacheState.STALE, reopened.stateOf("clip_small_green_light"))
        assertEquals(10, reopened.queryCatalog(scope = LibraryScope.CLIPS).size)
    }

    @Test
    fun markCatalogGenerationTurnsSeededEntriesStale() {
        var t = 1_000L
        val repo = DemoCacheRepository(LocalCacheStore(rootDir = tempDir, clock = { t }))
        val generation = repo.stats.value.generation
        t = 2_000L
        repo.markCatalogGeneration(generation + 1L)

        val stats = repo.stats.value
        assertEquals(generation + 1L, stats.generation)
        assertEquals(41, stats.catalogEntries)
        assertEquals(33, stats.staleCount)
        assertEquals(8, stats.uncachedCount)
        assertEquals(0, stats.cachedCount)
        assertEquals(25, stats.l2Entries)
        assertEquals(8, stats.l1Entries)
        assertEquals(CacheState.STALE, repo.stateOf("g_botanical"))
        assertEquals(CacheState.UNCACHED, repo.stateOf("g_cobalt_fold"))
    }

    @Test
    fun clearPreservesCatalogAndRestartDoesNotReseed() = runBlocking {
        val repo = DemoCacheRepository(newStore())
        val generation = repo.stats.value.generation
        repo.clearMetadataAndMedia()

        val cleared = repo.stats.value
        assertEquals(41, cleared.catalogEntries)
        assertEquals(0, cleared.l1Entries)
        assertEquals(0, cleared.l2Entries)
        assertEquals(0L, cleared.l1UsedBytes)
        assertEquals(0L, cleared.l2UsedBytes)
        assertEquals(0L, cleared.totalUsedBytes)
        assertEquals(41, cleared.uncachedCount)
        assertEquals(0, cleared.cachedCount)
        assertEquals(0, cleared.staleCount)
        assertEquals(generation, cleared.generation)

        // 重启后仍为空（L0 保留，不重新播种），列表与筛选统一推导为 UNCACHED。
        val reopened = DemoCacheRepository(newStore())
        assertEquals(cleared, reopened.stats.value)

        val repository = DemoLibraryRepository(reopened)
        val gallery = repository.pageGallery(GalleryFilter(), offset = 0, limit = 100)
        assertEquals(26, gallery.total)
        assertTrue(gallery.items.all { it.cacheState == CacheState.UNCACHED })
        val filtered = repository.pageGallery(
            GalleryFilter(cacheStates = setOf(CacheState.CACHED)),
            offset = 0,
            limit = 100,
        )
        assertEquals(0, filtered.total)
        assertEquals(CacheState.UNCACHED, repository.clip("clip_breathing_archive")!!.cacheState)
        assertEquals(
            CacheState.UNCACHED,
            repository.search("钴蓝").gallery.first { it.id == "g_cobalt_fold" }.cacheState,
        )

        // 另一份未清理的演示库：仓库推导状态与演示数据一致。
        val freshDir = Files.createTempDirectory("fullfold-demo-cache-fresh").toFile()
        val seededLibrary = DemoLibraryRepository(DemoCacheRepository(newStore(freshDir)))
        val seededGallery = seededLibrary.pageGallery(GalleryFilter(), offset = 0, limit = 100)
        DemoGalleryData.items.filter { it.status.inAll }.forEach { item ->
            assertEquals(item.cacheState, seededGallery.items.first { it.id == item.id }.cacheState)
        }
        DemoClipData.articles.forEach { article ->
            assertEquals(article.cacheState, seededLibrary.clip(article.id)!!.cacheState)
        }
    }

    @Test
    fun corruptIndexReseedsDemoCatalogSafely() {
        val repo = DemoCacheRepository(newStore())
        val original = repo.stats.value
        File(tempDir, LocalCacheStore.INDEX_FILE).writeText("corrupted\u0000\u0001index")

        val recovered = DemoCacheRepository(newStore())
        assertEquals(original, recovered.stats.value)
    }
}
