package com.lzjin.fullfold.data.cache

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class LocalCacheStoreTest {

    private lateinit var tempDir: File
    private var now = 1_000L
    private val clock: () -> Long = { now }

    @Before
    fun setUp() {
        tempDir = Files.createTempDirectory("fullfold-cache-test").toFile()
    }

    private fun policy(
        total: Long = 1_000L,
        l0: Long = 4_096L,
        l1: Long = 400L,
        l2: Long = 600L,
        ttl: Long = 0L,
    ) = CacheBudgetPolicy(
        totalBytes = total,
        l0MaxBytes = l0,
        l1MaxBytes = l1,
        l2MaxBytes = l2,
        entryTtlMillis = ttl,
    )

    private fun bytes(size: Int, fill: Byte = 7): ByteArray = ByteArray(size) { fill }

    private fun record(
        id: String,
        title: String = "标题 $id",
        scope: LibraryScope = LibraryScope.GALLERY,
        folderId: String = "fld_a",
        folderName: String = "文件夹A",
        tags: List<String> = listOf("标签"),
        source: String = "来源",
        author: String = "作者",
        publishedAt: String = "2026-11-20",
        mediaBytes: Long = 123L,
        status: ItemStatus = ItemStatus.NORMAL,
    ) = CatalogRecord(
        itemId = id,
        title = title,
        scope = scope,
        kind = if (scope == LibraryScope.CLIPS) "CLIP" else "IMAGE",
        folderId = folderId,
        folderName = folderName,
        tags = tags,
        source = source,
        author = author,
        publishedAt = publishedAt,
        mediaBytes = mediaBytes,
        status = status,
    )

    @Test
    fun putEvictsLayerLruWhenLayerCapExceeded() {
        val store = LocalCacheStore(rootDir = null, policy = policy(), clock = clock)
        now = 1_000
        assertTrue(store.put(CacheLayer.L1_METADATA, "a", "a", bytes(200)))
        now = 2_000
        assertTrue(store.put(CacheLayer.L1_METADATA, "b", "b", bytes(200)))
        now = 3_000
        // 读取 a 刷新最近访问，使 b 成为同层最旧。
        assertNotNull(store.get(CacheLayer.L1_METADATA, "a"))
        now = 4_000
        assertTrue(store.put(CacheLayer.L1_METADATA, "c", "c", bytes(150)))

        assertNotNull(store.get(CacheLayer.L1_METADATA, "a"))
        assertNotNull(store.get(CacheLayer.L1_METADATA, "c"))
        assertNull(store.get(CacheLayer.L1_METADATA, "b"))
        val stats = store.stats()
        assertEquals(350L, stats.l1UsedBytes)
        assertEquals(2, stats.l1Entries)
        assertTrue(store.entryMeta(CacheLayer.L1_METADATA, "a")!!.lastAccessMillis >= 3_000L)
    }

    @Test
    fun putEvictsOldestAcrossLayersWhenTotalExceeded() {
        val store = LocalCacheStore(
            rootDir = null,
            policy = policy(total = 500, l1 = 400, l2 = 400),
            clock = clock,
        )
        now = 100
        assertTrue(store.put(CacheLayer.L1_METADATA, "k1", "i1", bytes(250)))
        now = 200
        assertTrue(store.put(CacheLayer.L2_MEDIA, "k2", "i2", bytes(200)))
        now = 300
        assertTrue(store.touch(CacheLayer.L1_METADATA, "k1"))
        now = 400
        // L2 本层 350 ≤ 400，但 L1+L2 合计 600 > 500，淘汰最旧 k2。
        assertTrue(store.put(CacheLayer.L2_MEDIA, "k3", "i3", bytes(150)))

        assertNotNull(store.get(CacheLayer.L1_METADATA, "k1"))
        assertNotNull(store.get(CacheLayer.L2_MEDIA, "k3"))
        assertNull(store.get(CacheLayer.L2_MEDIA, "k2"))
        val stats = store.stats()
        assertEquals(400L, stats.totalUsedBytes)
        assertEquals(250L, stats.l1UsedBytes)
        assertEquals(150L, stats.l2UsedBytes)
    }

    @Test
    fun oversizedEntryIsRejectedWithoutEvictingOthers() {
        val store = LocalCacheStore(rootDir = null, policy = policy(), clock = clock)
        assertTrue(store.put(CacheLayer.L1_METADATA, "small", "s", bytes(100)))
        assertFalse(store.put(CacheLayer.L1_METADATA, "too-big", "big", bytes(401)))
        assertFalse(store.put(CacheLayer.L2_MEDIA, "too-big-total", "big2", bytes(1_001)))

        assertNotNull(store.get(CacheLayer.L1_METADATA, "small"))
        val stats = store.stats()
        assertEquals(100L, stats.totalUsedBytes)
        assertEquals(1, stats.l1Entries)
        assertEquals(0, stats.l2Entries)
    }

    @Test
    fun stateDerivationTracksEntriesGenerationAndTtl() {
        val store = LocalCacheStore(rootDir = null, policy = policy(), clock = clock)
        store.upsertCatalogRecord(record("g1"))
        store.upsertCatalogRecord(record("c1", scope = LibraryScope.CLIPS))

        assertEquals(CacheState.UNCACHED, store.stateOf("g1"))
        assertEquals(
            mapOf("g1" to CacheState.UNCACHED, "c1" to CacheState.UNCACHED),
            store.statesFor(listOf("g1", "c1")),
        )

        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(120)))
        assertTrue(store.put(CacheLayer.L1_METADATA, CacheKeys.l1Metadata("c1"), "c1", bytes(80)))
        assertEquals(CacheState.CACHED, store.stateOf("g1"))
        assertEquals(CacheState.CACHED, store.stateOf("c1"))
        assertEquals(2, store.stats().cachedCount)
        assertEquals(0, store.stats().staleCount)

        // 模拟 M3 commit/catalog 世代更新：旧世代条目变 STALE。
        store.markCatalogGeneration(2L)
        assertEquals(CacheState.STALE, store.stateOf("g1"))
        assertEquals(CacheState.STALE, store.stateOf("c1"))
        assertEquals(2, store.stats().staleCount)
        assertEquals(0, store.stats().cachedCount)

        // 新世代重新校验写入后恢复 CACHED。
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(120)))
        assertEquals(CacheState.CACHED, store.stateOf("g1"))
        assertEquals(CacheState.STALE, store.stateOf("c1"))
    }

    @Test
    fun ttlPolicyExpiresEntriesAsStale() {
        var t = 10_000L
        val store = LocalCacheStore(
            rootDir = null,
            policy = policy(total = 10_000, l1 = 5_000, l2 = 5_000, ttl = 1_000),
            clock = { t },
        )
        assertTrue(store.put(CacheLayer.L1_METADATA, "k", "item", bytes(10)))
        assertEquals(CacheState.CACHED, store.stateOf("item"))
        t += 999
        assertEquals(CacheState.CACHED, store.stateOf("item"))
        t += 2
        assertEquals(CacheState.STALE, store.stateOf("item"))
        // 读取不会刷新 validatedAt；重新写入校验后才恢复。
        assertNotNull(store.get(CacheLayer.L1_METADATA, "k"))
        assertEquals(CacheState.STALE, store.stateOf("item"))
        assertTrue(store.put(CacheLayer.L1_METADATA, "k", "item", bytes(10)))
        assertEquals(CacheState.CACHED, store.stateOf("item"))
    }

    @Test
    fun persistenceRoundtripRestoresStatsEntriesAndCatalog() {
        val payload1 = "Meta line 1\n\twith tab and 中文".toByteArray(Charsets.UTF_8)
        val payload2 = ByteArray(300) { (it % 251).toByte() }
        val store = LocalCacheStore(rootDir = tempDir, policy = policy(total = 10_000, l1 = 5_000, l2 = 5_000), clock = clock)
        store.upsertCatalogRecord(record("g1", title = "钴蓝折面 · 光影短片", tags = listOf("建筑", "蓝色")))
        store.upsertCatalogRecord(record("c1", title = "文章\t标题", scope = LibraryScope.CLIPS, status = ItemStatus.INBOX))
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", payload2))
        assertTrue(store.put(CacheLayer.L1_METADATA, CacheKeys.l1Metadata("c1"), "c1", payload1))
        store.markCatalogGeneration(3L)
        // 让旧世代条目变 STALE 后再增写一条当前世代对象。
        assertTrue(store.put(CacheLayer.L1_METADATA, "l1/meta/extra", "extra", bytes(20)))
        val expected = store.stats()

        val reloaded = LocalCacheStore(rootDir = tempDir, policy = policy(total = 10_000, l1 = 5_000, l2 = 5_000), clock = clock)
        assertEquals(expected, reloaded.stats())
        assertEquals(CacheState.STALE, reloaded.stateOf("g1"))
        assertEquals(CacheState.STALE, reloaded.stateOf("c1"))
        assertEquals(CacheState.CACHED, reloaded.stateOf("extra"))
        assertArrayEquals(payload2, reloaded.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1")))
        assertArrayEquals(payload1, reloaded.get(CacheLayer.L1_METADATA, CacheKeys.l1Metadata("c1")))

        val gallery = reloaded.queryCatalog(scope = LibraryScope.GALLERY)
        assertEquals(1, gallery.size)
        assertEquals("钴蓝折面 · 光影短片", gallery.single().title)
        assertEquals(listOf("建筑", "蓝色"), gallery.single().tags)
        assertEquals("文章\t标题", reloaded.catalogRecord("c1")?.title)
        assertEquals(ItemStatus.INBOX, reloaded.catalogRecord("c1")?.status)
        assertTrue(File(tempDir, LocalCacheStore.INDEX_FILE).isFile)
    }

    @Test
    fun corruptOrMissingIndexRebuildsSafely() {
        val missingDir = File(tempDir, "missing").apply { mkdirs() }
        val fresh = LocalCacheStore(rootDir = missingDir, policy = policy(), clock = clock)
        assertTrue(fresh.isCatalogEmpty())
        assertEquals(0L, fresh.stats().totalUsedBytes)

        // 写入合法数据后破坏索引。
        val store = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        store.upsertCatalogRecord(record("g1"))
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(50)))
        File(tempDir, LocalCacheStore.INDEX_FILE).writeText("not a valid fullfold cache index\nCATALOG\tX\n")

        val recovered = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        assertTrue(recovered.isCatalogEmpty())
        assertEquals(0, recovered.stats().l1Entries)
        assertEquals(0, recovered.stats().l2Entries)
        assertEquals(0L, recovered.stats().totalUsedBytes)
        assertEquals(LocalCacheStore.DEFAULT_GENERATION, recovered.generation)
        // 重建后可继续写入与持久化。
        recovered.upsertCatalogRecord(record("g2"))
        assertTrue(recovered.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g2"), "g2", bytes(30)))
        val again = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        assertEquals(1, again.stats().catalogEntries)
        assertNotNull(again.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g2")))
    }

    @Test
    fun missingOrCorruptPayloadIsDroppedOnReloadOrRead() {
        val store = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        store.upsertCatalogRecord(record("g1"))
        store.upsertCatalogRecord(record("g2"))
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(80, 1)))
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g2"), "g2", bytes(90, 2)))
        val objectsDir = File(tempDir, "objects/l2_media")
        val files = objectsDir.listFiles()!!.filter { it.name.endsWith(".bin") }
        assertEquals(2, files.size)

        // 删除 g1 的 payload 文件 → 重载时丢弃该条目。
        val g1Hash = LocalCacheStore.sha256Hex(CacheKeys.l2Media("g1").toByteArray(Charsets.UTF_8))
        File(objectsDir, "$g1Hash.bin").delete()
        val reloaded = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        assertEquals(CacheState.UNCACHED, reloaded.stateOf("g1"))
        assertEquals(CacheState.CACHED, reloaded.stateOf("g2"))

        // 篡改 g2 payload（长度不变、内容变化）→ 读取时哈希复核失败并自愈移除。
        val g2File = File(objectsDir, "${LocalCacheStore.sha256Hex(CacheKeys.l2Media("g2").toByteArray(Charsets.UTF_8))}.bin")
        val tampered = g2File.readBytes().also { it[0] = (it[0].toInt() xor 0xFF).toByte() }
        g2File.writeBytes(tampered)
        val afterTamper = LocalCacheStore(rootDir = tempDir, policy = policy(), clock = clock)
        assertEquals(CacheState.CACHED, afterTamper.stateOf("g2"))
        assertNull(afterTamper.get(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g2")))
        assertEquals(CacheState.UNCACHED, afterTamper.stateOf("g2"))
        assertEquals(0, afterTamper.stats().l2Entries)
    }

    @Test
    fun clearLayerAndClearMetadataAndMediaReleaseBytes() {
        val store = LocalCacheStore(rootDir = tempDir, policy = policy(total = 10_000, l1 = 5_000, l2 = 5_000), clock = clock)
        store.upsertCatalogRecord(record("g1"))
        store.upsertCatalogRecord(record("c1", scope = LibraryScope.CLIPS))
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(200)))
        assertTrue(store.put(CacheLayer.L1_METADATA, CacheKeys.l1Metadata("c1"), "c1", bytes(100)))
        store.markCatalogGeneration(5L)
        assertTrue(store.put(CacheLayer.L2_MEDIA, CacheKeys.l2Media("g1"), "g1", bytes(200)))

        store.clearLayer(CacheLayer.L2_MEDIA)
        assertEquals(0L, store.stats().l2UsedBytes)
        assertEquals(100L, store.stats().l1UsedBytes)
        assertEquals(CacheState.UNCACHED, store.stateOf("g1"))
        assertEquals(0, File(tempDir, "objects/l2_media").listFiles()?.size ?: 0)

        store.clearMetadataAndMedia()
        val stats = store.stats()
        assertEquals(0L, stats.l1UsedBytes)
        assertEquals(0L, stats.l2UsedBytes)
        assertEquals(0L, stats.totalUsedBytes)
        assertEquals(2, stats.catalogEntries)
        assertEquals(5L, stats.generation)
        assertEquals(2, stats.uncachedCount)
        assertNull(store.get(CacheLayer.L1_METADATA, CacheKeys.l1Metadata("c1")))
        assertNotNull(store.catalogRecord("g1"))

        store.clearLayer(CacheLayer.L0_CATALOG)
        assertEquals(0, store.stats().catalogEntries)
    }

    @Test
    fun removeTouchesAndCatalogQueryWork() {
        val store = LocalCacheStore(rootDir = null, policy = policy(total = 10_000, l1 = 5_000, l2 = 5_000), clock = clock)
        assertTrue(store.put(CacheLayer.L1_METADATA, "k1", "i1", bytes(120)))
        assertTrue(store.put(CacheLayer.L2_MEDIA, "k2", "i2", bytes(220)))
        now = 5_000
        assertTrue(store.touch("k1"))
        assertEquals(5_000L, store.entryMeta(CacheLayer.L1_METADATA, "k1")!!.lastAccessMillis)
        assertTrue(store.remove(CacheLayer.L2_MEDIA, "k2"))
        assertFalse(store.remove(CacheLayer.L2_MEDIA, "k2"))
        assertEquals(120L, store.stats().totalUsedBytes)

        store.upsertCatalogRecord(record("g1", title = "钴蓝折面", tags = listOf("建筑", "蓝色"), folderName = "建筑几何", source = "合成图像"))
        store.upsertCatalogRecord(record("g2", title = "温室蕨类", tags = listOf("自然"), folderId = "fld_b", folderName = "自然远方", author = "林屿"))
        store.upsertCatalogRecord(record("c1", title = "档案馆", scope = LibraryScope.CLIPS, tags = listOf("空间"), status = ItemStatus.INBOX, author = "林屿"))

        assertEquals(listOf("g1"), store.queryCatalog(text = "蓝色").map { it.itemId })
        assertEquals(listOf("g1"), store.queryCatalog(text = "合成 蓝色").map { it.itemId })
        assertEquals(listOf("g2", "c1"), store.queryCatalog(text = "林屿").map { it.itemId })
        assertEquals(3, store.queryCatalog().size)
        assertEquals(listOf("c1"), store.queryCatalog(scope = LibraryScope.CLIPS).map { it.itemId })
        assertEquals(listOf("c1"), store.queryCatalog(status = ItemStatus.INBOX).map { it.itemId })
        assertEquals(listOf("g2"), store.queryCatalog(folderId = "fld_b").map { it.itemId })
        assertEquals(listOf("c1"), store.queryCatalog(tag = "空间").map { it.itemId })
        assertTrue(store.queryCatalog(text = "不存在的关键词").isEmpty())
    }

    @Test
    fun catalogRespectsSmallL0CapWithLruEviction() {
        val store = LocalCacheStore(
            rootDir = null,
            policy = CacheBudgetPolicy(totalBytes = 10_000, l0MaxBytes = 300, l1MaxBytes = 5_000, l2MaxBytes = 5_000),
            clock = clock,
        )
        now = 1_000
        listOf("first", "second", "third", "fourth", "fifth").forEachIndexed { index, id ->
            now = 1_000L + index * 100
            store.upsertCatalogRecord(record(id, title = "条目 $id", folderId = "f", folderName = "夹", tags = listOf("t"), source = "s", author = "a"))
        }
        val records = store.catalogRecords()
        assertTrue(records.size in 1..4)
        assertNotNull(store.catalogRecord("fifth"))
        assertNull(store.catalogRecord("first"))
        assertTrue(store.stats().l0UsedBytes <= 300L || records.size == 1)
    }

    @Test
    fun batchUpsertMatchesSequentialWritesIncludingCapEviction() {
        val ts = 50_000L
        val batchDir = File(tempDir, "batch-eq").apply { mkdirs() }
        val seqDir = File(tempDir, "seq-eq").apply { mkdirs() }
        val batchStore = LocalCacheStore(rootDir = batchDir, policy = policy(l0 = 1_500), clock = { ts })
        val seqStore = LocalCacheStore(rootDir = seqDir, policy = policy(l0 = 1_500), clock = { ts })
        val records = (1..80).map { i ->
            record("b$i", title = "批量条目$i", folderId = "f${i % 3}", tags = listOf("t${i % 5}"))
        } + record("b40", title = "覆盖后的 b40", folderId = "f9", tags = listOf("覆盖"))

        batchStore.upsertCatalogRecords(records)
        records.forEach { seqStore.upsertCatalogRecord(it) }

        assertEquals(seqStore.catalogRecords(), batchStore.catalogRecords())
        assertEquals(seqStore.stats(), batchStore.stats())
        assertEquals(1, batchStore.persistWrites)
        assertEquals(records.size, seqStore.persistWrites)
        assertEquals(
            File(seqDir, LocalCacheStore.INDEX_FILE).readText(),
            File(batchDir, LocalCacheStore.INDEX_FILE).readText(),
        )
    }

    @Test
    fun batchUpsertL0CapEvictsOldestByLruAndKeepsLastWritten() {
        val ts = 60_000L
        val batchStore = LocalCacheStore(
            rootDir = null,
            policy = policy(total = 100_000, l0 = 700, l1 = 10_000, l2 = 10_000),
            clock = { ts },
        )
        val seqStore = LocalCacheStore(
            rootDir = null,
            policy = policy(total = 100_000, l0 = 700, l1 = 10_000, l2 = 10_000),
            clock = { ts },
        )
        val records = (1..40).map { i ->
            record("c$i", title = "条目$i", folderId = "f", folderName = "夹", tags = listOf("t"), source = "s", author = "a")
        }
        batchStore.upsertCatalogRecords(records)
        records.forEach { seqStore.upsertCatalogRecord(it) }

        val kept = batchStore.catalogRecords()
        assertEquals(seqStore.catalogRecords(), kept)
        assertEquals(seqStore.stats(), batchStore.stats())
        assertTrue(kept.size in 2 until records.size)
        assertNotNull(batchStore.catalogRecord("c40"))
        assertNull(batchStore.catalogRecord("c1"))
        assertTrue(batchStore.stats().l0UsedBytes <= 700L || kept.size == 1)
    }

    @Test
    fun batchUpsertPersistsIndexOnlyOnceAndReloadsAllRecords() {
        val dir = File(tempDir, "batch-persist").apply { mkdirs() }
        val store = LocalCacheStore(rootDir = dir, policy = policy(l0 = 1_000_000), clock = { 70_000L })
        assertEquals(0, store.persistWrites)
        store.upsertCatalogRecords(emptyList())
        assertEquals(0, store.persistWrites)

        val records = (1..120).map { i -> record("p$i", title = "落盘$i") }
        store.upsertCatalogRecords(records)
        assertEquals(1, store.persistWrites)
        store.upsertCatalogRecord(record("p121"))
        assertEquals(2, store.persistWrites)

        val reloaded = LocalCacheStore(rootDir = dir, policy = policy(l0 = 1_000_000), clock = { 70_000L })
        assertEquals(121, reloaded.stats().catalogEntries)
        assertEquals("落盘120", reloaded.catalogRecord("p120")?.title)
        assertEquals("p121", reloaded.catalogRecord("p121")?.itemId)
    }
}
