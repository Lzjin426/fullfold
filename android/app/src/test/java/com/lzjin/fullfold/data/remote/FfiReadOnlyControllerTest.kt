package com.lzjin.fullfold.data.remote

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest

@OptIn(ExperimentalCoroutinesApi::class)
class FfiReadOnlyControllerTest {

    private class FakeSource(
        override val config: RemoteReadConfig,
        private val catalog: suspend (Int, Int) -> RemoteCatalogPage,
        private val media: suspend (String, String) -> RemoteMediaFile,
    ) : RemoteReadOnlySource {
        var cancelCalls = 0
        var closeCalls = 0
        val catalogRequests = mutableListOf<Pair<Int, Int>>()
        val mediaRequests = mutableListOf<Pair<String, String>>()

        override suspend fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage {
            catalogRequests += offset to pageSize
            return catalog(offset, pageSize)
        }

        override suspend fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile {
            mediaRequests += itemId to destDir
            return media(itemId, destDir)
        }

        override fun cancel() {
            cancelCalls++
        }

        override fun close() {
            closeCalls++
        }
    }

    private fun TestScope.newController(
        config: RemoteReadConfig = RemoteReadConfig(),
        pageSize: Int = 2,
        sources: List<FakeSource>? = null,
        factory: (RemoteReadConfig) -> RemoteReadOnlySource,
    ): FfiReadOnlyController = FfiReadOnlyController(
        scope = this,
        config = config,
        requestedPageSize = pageSize,
        sourceFactory = factory,
        ioDispatcher = UnconfinedTestDispatcher(testScheduler),
    )

    private fun page(
        offset: Int,
        items: List<RemoteCatalogItem>,
        itemsTotal: Int = 5,
        pageSize: Int = 2,
        requests: Int = 5,
    ): RemoteCatalogPage = RemoteCatalogPage(
        headSeq = 1,
        headId = "head-1",
        commitSha = "cb0ba5ca1111",
        treeSha = "8a747eac2222",
        entriesTotal = itemsTotal,
        itemsTotal = itemsTotal,
        offset = offset,
        pageSize = pageSize,
        items = items,
        requests = requests,
        elapsedMs = 50,
    )

    private fun item(id: String, title: String = "标题-$id"): RemoteCatalogItem = RemoteCatalogItem(
        id = id,
        title = title,
        kind = "image",
        sourceUrl = "https://example.test/$id",
        itemPath = "2026/12/$id/item.json",
        itemSha256 = "a".repeat(64),
        itemBytes = 600,
        verified = true,
    )

    private fun tempMedia(dir: File, itemId: String, bytes: ByteArray): RemoteMediaFile {
        val file = File(dir, "$itemId.png").apply { writeBytes(bytes) }
        val sha = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
        return RemoteMediaFile(itemId, file.absolutePath, sha, bytes.size.toLong(), "image/png", true, 2, 30)
    }

    private fun TestScope.threePageSource(): FakeSource = FakeSource(
        config = RemoteReadConfig(),
        catalog = { offset, size ->
            assertEquals(2, size)
            when (offset) {
                0 -> page(0, listOf(item("a"), item("b")), requests = 5)
                2 -> page(2, listOf(item("c"), item("d")), requests = 7)
                4 -> page(4, listOf(item("e")), pageSize = 2, requests = 8)
                else -> page(offset, emptyList(), requests = 9)
            }
        },
        media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
    )

    @Test
    fun initialStateExposesConfigAndClampsPageSize() = runTest {
        val controller = newController(pageSize = 99) { error("unused") }
        val state = controller.state.value
        assertEquals("http://10.0.2.2:8787", state.config.baseUrl)
        assertEquals("sync", state.config.prefix)
        assertEquals(4000, state.config.timeoutMs)
        assertEquals(RemoteReadConfig.MAX_PAGE_SIZE, state.pageSize)
        assertFalse(state.busy)
        assertNull(state.page)
        assertTrue(state.items.isEmpty())
        assertNull(state.error)
        assertFalse(state.hasMore)
        assertNull(state.selectedItem)
    }

    @Test
    fun firstPageSetsItemsAndPagingMetadata() = runTest {
        val source = threePageSource()
        var openedConfig: RemoteReadConfig? = null
        val controller = newController { config -> openedConfig = config; source }
        controller.loadCatalog()
        advanceUntilIdle()

        val state = controller.state.value
        assertEquals(RemoteReadConfig.DEFAULT_BASE_URL, openedConfig?.baseUrl)
        assertFalse(state.busy)
        assertNull(state.error)
        assertEquals(FfiAction.READ, state.lastAction)
        assertEquals(listOf("a", "b"), state.items.map { it.id })
        assertEquals(2, state.nextOffset)
        assertTrue(state.hasMore)
        assertEquals("a", state.selectedItemId)
        assertEquals(5, state.page?.itemsTotal)
        assertEquals(2, state.page?.pageSize)
        assertEquals(1L, state.page?.headSeq)
        assertEquals(listOf(0 to 2), source.catalogRequests)
        assertTrue(state.log.any { it.code == FfiLogCode.READ_START })
        assertTrue(state.log.any { it.code == FfiLogCode.READ_OK && it.detail.contains("items=2/5") })
    }

    @Test
    fun nextPageAppendsAndStopsAtEndThenReportsOutOfRange() = runTest {
        val source = threePageSource()
        val controller = newController { source }
        controller.loadCatalog()
        advanceUntilIdle()
        controller.loadNextPage()
        advanceUntilIdle()

        var state = controller.state.value
        assertEquals(listOf("a", "b", "c", "d"), state.items.map { it.id })
        assertEquals(4, state.nextOffset)
        assertTrue(state.hasMore)
        assertEquals(2, state.page?.offset)
        assertEquals(listOf(0 to 2, 2 to 2), source.catalogRequests)

        controller.loadNextPage()
        advanceUntilIdle()
        state = controller.state.value
        assertEquals(listOf("a", "b", "c", "d", "e"), state.items.map { it.id })
        assertEquals(6, state.nextOffset)
        assertFalse(state.hasMore)
        assertEquals(3, source.catalogRequests.size)
        assertTrue(state.log.any { it.code == FfiLogCode.NEXT_OK && it.detail.contains("loaded=5/5") })

        // 越界：不再发请求，只记 NEXT_OUT_OF_RANGE。
        controller.loadNextPage()
        advanceUntilIdle()
        state = controller.state.value
        assertEquals(3, source.catalogRequests.size)
        assertEquals(listOf("a", "b", "c", "d", "e"), state.items.map { it.id })
        assertEquals(FfiLogCode.NEXT_OUT_OF_RANGE, state.log.last().code)
    }

    @Test
    fun nextPageDeduplicatesAndStopsOnEmptyPage() = runTest {
        val duplicateSource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { offset, _ ->
                when (offset) {
                    0 -> page(0, listOf(item("a"), item("b")))
                    else -> page(offset, listOf(item("b"), item("c")), requests = 7)
                }
            },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val dedupeController = newController { duplicateSource }
        dedupeController.loadCatalog()
        advanceUntilIdle()
        dedupeController.loadNextPage()
        advanceUntilIdle()
        val deduped = dedupeController.state.value
        assertEquals(listOf("a", "b", "c"), deduped.items.map { it.id })
        assertEquals(4, deduped.nextOffset)
        assertTrue(deduped.hasMore)

        val emptySource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { offset, _ ->
                if (offset == 0) page(0, listOf(item("a"), item("b"))) else page(offset, emptyList(), requests = 7)
            },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val emptyController = newController { emptySource }
        emptyController.loadCatalog()
        advanceUntilIdle()
        emptyController.loadNextPage()
        advanceUntilIdle()
        val emptyState = emptyController.state.value
        assertEquals(listOf("a", "b"), emptyState.items.map { it.id })
        assertFalse(emptyState.hasMore)
        assertEquals(2, emptySource.catalogRequests.size)
    }

    @Test
    fun catalogFailureSetsMappedErrorAndReleasesSource() = runTest {
        val source = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Network("503 from server")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val controller = newController { source }
        controller.loadCatalog()
        advanceUntilIdle()
        val state = controller.state.value
        assertFalse(state.busy)
        val error = state.error
        assertTrue(error is RemoteReadError.Network)
        assertEquals("503 from server", error?.detail)
        assertFalse(state.errorExpected)
        assertTrue(state.items.isEmpty())
        assertNull(state.page)
        assertEquals(1, source.closeCalls)
        assertTrue(state.log.any { it.code == FfiLogCode.READ_FAILED && it.detail.contains("Network") })
    }

    @Test
    fun staleResultFromSupersededReadIsDropped() = runTest {
        val gate = CompletableDeferred<RemoteCatalogPage>()
        val first = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> withContext(NonCancellable) { gate.await() } },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val second = FakeSource(
            config = RemoteReadConfig(),
            catalog = { offset, _ -> page(offset, listOf(item("new-1"), item("new-2")), requests = 6) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val sources = ArrayDeque(listOf(first, second))
        val controller = newController { sources.removeFirst() }

        controller.loadCatalog()
        runCurrent() // 第一次读取挂在 gate 上
        controller.loadCatalog() // 新请求取代旧请求
        advanceUntilIdle()
        assertEquals(listOf("new-1", "new-2"), controller.state.value.items.map { it.id })

        gate.complete(page(0, listOf(item("old-1"), item("old-2")), requests = 5))
        advanceUntilIdle()
        val state = controller.state.value
        assertEquals(listOf("new-1", "new-2"), state.items.map { it.id })
        assertEquals(6, state.page?.requests)
        assertTrue(state.log.any { it.code == FfiLogCode.STALE_DROPPED })
    }

    @Test
    fun leavePageDropsInFlightResultAndClosesSession() = runTest {
        val gate = CompletableDeferred<RemoteCatalogPage>()
        val source = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> withContext(NonCancellable) { gate.await() } },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val controller = newController { source }
        controller.loadCatalog()
        runCurrent()
        assertTrue(controller.state.value.busy)

        controller.onLeave()
        assertFalse(controller.state.value.busy)
        assertEquals(1, source.cancelCalls)
        assertEquals(1, source.closeCalls)

        gate.complete(page(0, listOf(item("late")), requests = 5))
        advanceUntilIdle()
        val state = controller.state.value
        assertNull(state.page)
        assertTrue(state.items.isEmpty())
        assertNull(state.selectedItemId)
        assertTrue(state.log.any { it.code == FfiLogCode.STALE_DROPPED && it.detail.contains("action=read") })
    }

    @Test
    fun leaveResetsStateSoReentryStartsClean() = runTest {
        val source = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Timeout("request timed out")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val controller = newController { source }
        controller.runTimeoutTest()
        advanceUntilIdle()
        assertNotNull(controller.state.value.error)
        assertTrue(controller.state.value.log.isNotEmpty())

        controller.onLeave()
        val state = controller.state.value
        assertFalse(state.busy)
        assertNull(state.page)
        assertTrue(state.items.isEmpty())
        assertNull(state.selectedItemId)
        assertNull(state.media)
        assertNull(state.mediaVerifiedLocally)
        assertNull(state.error)
        assertFalse(state.errorExpected)
        assertNull(state.lastAction)
        assertTrue(state.log.isEmpty())
        assertEquals(controller.pageSize, state.pageSize)
    }

    @Test
    fun openMediaVerifiesLocalShaAndReusesSessionForSelectedItem() = runTest {
        val dir = Files.createTempDirectory("ffi-media-test").toFile()
        try {
            val bytes = ByteArray(608) { index -> (index % 251).toByte() }
            val source = FakeSource(
                config = RemoteReadConfig(),
                catalog = { offset, _ -> page(offset, listOf(item("a"), item("b"))) },
                media = { id, dest -> tempMedia(dir, id, bytes) },
            )
            val controller = newController { source }
            controller.loadCatalog()
            advanceUntilIdle()

            val destDir = File(dir, "ffi-media").absolutePath
            controller.openSelectedMedia(destDir)
            advanceUntilIdle()
            var state = controller.state.value
            assertFalse(state.busy)
            assertNull(state.error)
            assertEquals(FfiAction.MEDIA, state.lastAction)
            assertNotNull(state.media)
            assertEquals("a", state.media?.itemId)
            assertTrue(state.media?.verified == true)
            assertEquals(true, state.mediaVerifiedLocally)
            assertEquals(listOf("a" to destDir), source.mediaRequests)
            // 复用同一会话（目录读取后未重新 open / close）。
            assertEquals(0, source.closeCalls)
            assertTrue(state.log.any { it.code == FfiLogCode.MEDIA_OK && it.detail.contains("localSha=ok") })

            // 切换条目：清空旧媒体并按选中条目打开。
            controller.selectItem("b")
            state = controller.state.value
            assertEquals("b", state.selectedItemId)
            assertNull(state.media)
            assertNull(state.mediaVerifiedLocally)
            controller.openSelectedMedia(destDir)
            advanceUntilIdle()
            state = controller.state.value
            assertEquals("b", state.media?.itemId)
            assertEquals(true, state.mediaVerifiedLocally)
            assertEquals(listOf("a" to destDir, "b" to destDir), source.mediaRequests)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun openMediaReportsShaMismatchAndErrors() = runTest {
        val dir = Files.createTempDirectory("ffi-media-bad").toFile()
        try {
            val bytes = ByteArray(32) { 1 }
            val source = FakeSource(
                config = RemoteReadConfig(),
                catalog = { offset, _ -> page(offset, listOf(item("a"), item("b"))) },
                media = { id, dest -> tempMedia(dir, id, bytes).copy(sha256 = "0".repeat(64)) },
            )
            val controller = newController { source }
            controller.loadCatalog()
            advanceUntilIdle()
            controller.openSelectedMedia(dir.absolutePath)
            advanceUntilIdle()
            assertEquals(false, controller.state.value.mediaVerifiedLocally)
            assertTrue(controller.state.value.log.any { it.code == FfiLogCode.MEDIA_OK && it.detail.contains("localSha=mismatch") })

            // 未读取目录时打开媒体：明确报错且不发请求。
            val empty = FakeSource(
                config = RemoteReadConfig(),
                catalog = { _, _ -> page(0, emptyList()) },
                media = { id, dest -> tempMedia(dir, id, bytes) },
            )
            val emptyController = newController { empty }
            emptyController.openSelectedMedia(dir.absolutePath)
            advanceUntilIdle()
            val error = emptyController.state.value.error
            assertTrue(error is RemoteReadError.InvalidConfig)
            assertFalse(emptyController.state.value.errorExpected)
            assertTrue(empty.mediaRequests.isEmpty())

            // 媒体读取失败映射（NotFound）。
            val failing = FakeSource(
                config = RemoteReadConfig(),
                catalog = { offset, _ -> page(offset, listOf(item("a"), item("b"))) },
                media = { _, _ -> throw RemoteReadException(RemoteReadError.NotFound("o/media 404")) },
            )
            val failingController = newController { failing }
            failingController.loadCatalog()
            advanceUntilIdle()
            failingController.openSelectedMedia(dir.absolutePath)
            advanceUntilIdle()
            val mediaError = failingController.state.value.error
            assertTrue(mediaError is RemoteReadError.NotFound)
            assertFalse(failingController.state.value.errorExpected)
            assertNull(failingController.state.value.media)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun timeoutTestExpectsTimedOutAndReleasesTestSession() = runTest {
        val testSource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Timeout("request timed out")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        var openedConfig: RemoteReadConfig? = null
        val controller = newController { cfg -> openedConfig = cfg; testSource }
        controller.runTimeoutTest()
        advanceUntilIdle()
        val state = controller.state.value
        assertEquals("stall", openedConfig?.prefix)
        assertEquals(600, openedConfig?.timeoutMs)
        assertFalse(state.busy)
        assertTrue(state.error is RemoteReadError.Timeout)
        assertTrue(state.errorExpected)
        assertEquals(FfiAction.TIMEOUT_TEST, state.lastAction)
        assertTrue(state.log.any { it.code == FfiLogCode.TIMEOUT_OK })
        assertEquals(1, testSource.closeCalls)
        assertEquals(1, testSource.cancelCalls)
    }

    @Test
    fun timeoutTestFailsWhenOperationSucceeds() = runTest {
        val source = FakeSource(
            config = RemoteReadConfig(),
            catalog = { offset, _ -> page(offset, listOf(item("a"))) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val controller = newController { source }
        controller.runTimeoutTest()
        advanceUntilIdle()
        val state = controller.state.value
        assertFalse(state.errorExpected)
        assertTrue(state.error is RemoteReadError.Protocol)
        assertTrue(state.log.any { it.code == FfiLogCode.TIMEOUT_UNEXPECTED })
    }

    @Test
    fun cancelTestCallsCancelAfterDelayAndExpectsCancelled() = runTest {
        val gate = CompletableDeferred<RemoteCatalogPage>()
        var cancelAtMs = -1L
        val start = testScheduler.currentTime
        val cancelingSource = object : RemoteReadOnlySource {
            override val config = RemoteReadConfig()
            override suspend fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage {
                try {
                    return gate.await()
                } catch (e: kotlinx.coroutines.CancellationException) {
                    throw RemoteReadException(RemoteReadError.Cancelled("gate cancelled"))
                }
            }

            override suspend fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile =
                throw RemoteReadException(RemoteReadError.NotFound("unused"))

            override fun cancel() {
                cancelAtMs = testScheduler.currentTime - start
                gate.completeExceptionally(RemoteReadException(RemoteReadError.Cancelled("cancelled by test")))
            }

            override fun close() {}
        }
        var openedConfig: RemoteReadConfig? = null
        val controller = newController { cfg -> openedConfig = cfg; cancelingSource }
        controller.runCancelTest()
        advanceUntilIdle()
        val state = controller.state.value
        assertEquals("slow", openedConfig?.prefix)
        assertEquals(RemoteReadConfig.DEFAULT_TIMEOUT_MS, openedConfig?.timeoutMs)
        assertEquals(RemoteReadConfig.CANCEL_TEST_DELAY_MS, cancelAtMs)
        assertFalse(state.busy)
        assertTrue(state.error is RemoteReadError.Cancelled)
        assertTrue(state.errorExpected)
        assertTrue(state.log.any { it.code == FfiLogCode.CANCEL_CALLED })
        assertTrue(state.log.any { it.code == FfiLogCode.CANCEL_OK })
    }

    @Test
    fun cancelTestFailsWhenOperationSucceeds() = runTest {
        val source = FakeSource(
            config = RemoteReadConfig(),
            catalog = { offset, _ -> page(offset, listOf(item("a"))) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val controller = newController { source }
        controller.runCancelTest()
        advanceUntilIdle()
        val state = controller.state.value
        assertFalse(state.errorExpected)
        assertTrue(state.error is RemoteReadError.Protocol)
        assertTrue(state.log.any { it.code == FfiLogCode.CANCEL_UNEXPECTED })
    }

    @Test
    fun errorTestAcceptsNotFoundOrNetworkAndFlagsOtherErrors() = runTest {
        val notFoundSource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.NotFound("head.json 404")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        var openedConfig: RemoteReadConfig? = null
        val notFoundController = newController { cfg -> openedConfig = cfg; notFoundSource }
        notFoundController.runErrorTest()
        advanceUntilIdle()
        var state = notFoundController.state.value
        assertEquals("missing", openedConfig?.prefix)
        assertTrue(state.error is RemoteReadError.NotFound)
        assertTrue(state.errorExpected)
        assertEquals(FfiAction.ERROR_TEST, state.lastAction)
        assertTrue(state.log.any { it.code == FfiLogCode.ERROR_MATCHED })
        assertEquals(1, notFoundSource.closeCalls)

        val networkSource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Network("connection refused")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val networkController = newController { networkSource }
        networkController.runErrorTest()
        advanceUntilIdle()
        state = networkController.state.value
        assertTrue(state.error is RemoteReadError.Network)
        assertTrue(state.errorExpected)

        val protocolSource = FakeSource(
            config = RemoteReadConfig(),
            catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Protocol("bad tree")) },
            media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
        )
        val protocolController = newController { protocolSource }
        protocolController.runErrorTest()
        advanceUntilIdle()
        state = protocolController.state.value
        assertTrue(state.error is RemoteReadError.Protocol)
        assertFalse(state.errorExpected)
        assertTrue(state.log.any { it.code == FfiLogCode.ERROR_UNEXPECTED })
    }

    @Test
    fun logIsBoundedAndClearable() = runTest {
        val source = threePageSource()
        val controller = newController { source }
        controller.loadCatalog()
        advanceUntilIdle()
        repeat(50) { controller.loadNextPage() }
        advanceUntilIdle()
        val state = controller.state.value
        assertTrue(state.log.size <= FfiReadOnlyController.MAX_LOG_ENTRIES)
        assertFalse(state.log.isEmpty())
        controller.clearLog()
        assertTrue(controller.state.value.log.isEmpty())
    }

    @Test
    fun readFailureThenRetryCreatesFreshSource() = runTest {
        var calls = 0
        val sources = ArrayDeque(
            listOf(
                FakeSource(
                    config = RemoteReadConfig(),
                    catalog = { _, _ -> throw RemoteReadException(RemoteReadError.Network("first fails")) },
                    media = { id, dir -> FfiReadOnlySourceTest.sampleMedia(id, dir) },
                ),
                threePageSource(),
            ),
        )
        val controller = newController { calls++; sources.removeFirst() }
        controller.loadCatalog()
        advanceUntilIdle()
        assertTrue(controller.state.value.error is RemoteReadError.Network)

        controller.loadCatalog()
        advanceUntilIdle()
        assertEquals(2, calls)
        assertNull(controller.state.value.error)
        assertEquals(listOf("a", "b"), controller.state.value.items.map { it.id })
    }

    @Test
    fun unavailableSourceSurfacesErrorWithoutCrash() = runTest {
        val controller = newController {
            throw RemoteReadException(RemoteReadError.Unavailable("native library unavailable: libfullfold_android_ffi.so"))
        }
        controller.loadCatalog()
        advanceUntilIdle()
        val state = controller.state.value
        assertFalse(state.busy)
        val error = state.error
        assertTrue(error is RemoteReadError.Unavailable)
        assertTrue(error?.detail?.contains("libfullfold_android_ffi.so") == true)
        assertNull(state.page)
        assertTrue(state.log.any { it.code == FfiLogCode.READ_FAILED })
    }
}
