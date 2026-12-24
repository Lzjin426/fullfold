package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import uniffi.fullfold_android_ffi.FfiException

class WorkerRemoteClientTest {

    private lateinit var tempDir: File
    private val fixedClock = 1_766_700_000_000L

    @Before
    fun setUp() {
        tempDir = Files.createTempDirectory("fullfold-b1-client").toFile()
    }

    @After
    fun tearDown() {
        runCatching { tempDir.deleteRecursively() }
    }

    private fun connection(
        baseUrl: String = RemoteTestFixtures.BASE_URL,
        token: String = RemoteTestFixtures.TOKEN,
        libraryId: String = RemoteTestFixtures.LIBRARY_ID,
        label: String = "测试手机",
    ) = RemoteConnection(baseUrl, token, libraryId, label, 1_000L)

    private fun newClient(
        sessionFactory: WorkerSessionFactory = WorkerSessionFactory { _, _, _ ->
            FakeWorkerSession(itemsProvider = { emptyList() })
        },
        pairer: WorkerPairer = FakeWorkerPairer(),
        timeoutMs: Int = WorkerRemoteClient.DEFAULT_TIMEOUT_MS,
    ) = WorkerRemoteClient(
        sessionFactory = sessionFactory,
        pairer = pairer,
        timeoutMs = timeoutMs,
        ioDispatcher = Dispatchers.Unconfined,
        clock = { fixedClock },
        tempDirProvider = { File(tempDir, "preview-tmp") },
    )

    @Test
    fun inMemoryStoreRoundTripAndConnectionToStringRedactsToken() {
        val secret = "qm_synthetic_secret_token_1234567890"
        val conn = RemoteConnection("http://10.0.2.2:18787", secret, "lib_x", "My Phone", 42L)
        val rendered = conn.toString()
        assertFalse(rendered.contains(secret))
        assertTrue(rendered.contains("<redacted>"))
        assertTrue(rendered.contains("lib_x"))

        val store = InMemoryRemoteConnectionStore()
        assertNull(store.read())
        assertTrue(store.write(conn))
        assertEquals(conn, store.read())
        store.clear()
        assertNull(store.read())
        store.clear()
    }

    @Test
    fun pairMapsAllErrorCodesWithoutLeakingSecrets() = runTest {
        val secretToken = "qm_LEAKSECRETTOKEN1234567890abcdef"
        val secretCode = "qp_LEAKCODE20261225abcdef"
        val cases = listOf(
            FfiException.Protocol("pair_expired: 配对短码已过期") to "pair_expired",
            FfiException.Protocol("pair_used: 配对短码已被使用") to "pair_used",
            FfiException.Protocol("pair_invalid: 配对短码无效") to "pair_invalid",
            FfiException.Protocol("配对响应缺少 token 字段") to "pair_protocol",
            FfiException.InvalidConfig("invalid_request: 配对请求参数非法") to "invalid_request",
            FfiException.InvalidConfig("baseUrl must start with http:// or https://") to "invalid_config",
            FfiException.NotFound("旧版 Worker 不支持移动配对（HTTP 404）") to "server_outdated",
            FfiException.Network("too_many_mobile_tokens: 手机只读凭据数量已达上限") to "too_many_mobile_tokens",
            FfiException.Network("配对请求未通过认证（HTTP 401）") to "pair_unauthorized",
            FfiException.Network("配对服务暂不可用（HTTP 503）") to "service_unavailable",
            FfiException.Network("配对请求失败（HTTP 500）") to "network",
            FfiException.TimedOut() to "timeout",
            FfiException.Cancelled() to "cancelled",
            FfiException.Io("disk full $secretToken") to "io",
            UnsatisfiedLinkError("libfullfold_android_ffi.so missing $secretToken") to "unavailable",
        )
        cases.forEach { (throwable, expectedCode) ->
            val pairer = FakeWorkerPairer(error = throwable)
            val client = newClient(pairer = pairer)
            try {
                client.pair(RemoteTestFixtures.BASE_URL, "qp_test_valid_20261225", "Phone")
                fail("expected PairException for $expectedCode")
            } catch (e: PairException) {
                assertEquals("code for ${throwable::class.simpleName}", expectedCode, e.failure.code)
                assertTrue(e.failure.message.isNotBlank())
                assertFalse(e.failure.message.contains(secretToken))
                assertFalse(e.failure.detail.contains(secretToken))
                assertFalse(e.failure.toString().contains(secretToken))
                assertFalse(e.message.orEmpty().contains(secretToken))
            }
            assertEquals(1, pairer.calls)
        }

        // 底层文案若意外混入令牌/配对码/Bearer，也必须脱敏。
        val leaky = FfiException.Network("pair failed Bearer $secretToken code=$secretCode $secretToken")
        val leakyClient = newClient(pairer = FakeWorkerPairer(error = leaky))
        try {
            leakyClient.pair(RemoteTestFixtures.BASE_URL, secretCode, null)
            fail("expected PairException")
        } catch (e: PairException) {
            assertEquals("network", e.failure.code)
            val all = e.failure.message + e.failure.detail + e.failure.toString() + e.message.orEmpty()
            assertFalse(all.contains(secretToken))
            assertFalse(all.contains(secretCode))
            assertFalse(all.contains("Bearer "))
            assertTrue(e.failure.detail.contains("<redacted>"))
        }
    }

    @Test
    fun pairRejectsInvalidInputsBeforeCallingFfi() = runTest {
        val pairer = FakeWorkerPairer()
        val client = newClient(pairer = pairer)

        assertPairFailure("invalid_config") { client.pair("ftp://10.0.2.2:18787", "qp_x", null) }
        assertPairFailure("invalid_config") { client.pair("http://bad host", "qp_x", null) }
        assertPairFailure("invalid_request") { client.pair(RemoteTestFixtures.BASE_URL, "   ", null) }
        assertPairFailure("invalid_request") {
            client.pair(RemoteTestFixtures.BASE_URL, "qp_x", "x".repeat(WorkerRemoteClient.MAX_LABEL_LENGTH + 1))
        }
        assertEquals(0, pairer.calls)
    }

    @Test
    fun pairNormalizesAndForwardsArguments() = runTest {
        val pairer = FakeWorkerPairer()
        val client = newClient(pairer = pairer)
        val result = client.pair("  http://10.0.2.2:18787/  ", "  qp_test_valid_20261225  ", "  我的手机  ")
        assertEquals(RemoteTestFixtures.TOKEN, result.token)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, result.libraryId)
        assertEquals("http://10.0.2.2:18787", pairer.lastBaseUrl)
        assertEquals("qp_test_valid_20261225", pairer.lastCode)
        assertEquals("我的手机", pairer.lastLabel)
        assertEquals(WorkerRemoteClient.DEFAULT_TIMEOUT_MS, pairer.lastTimeoutMs)
        assertFalse(result.toString().contains(RemoteTestFixtures.TOKEN))
        assertTrue(result.toString().contains("<redacted>"))

        val resultBlankLabel = client.pair("http://10.0.2.2:18787", "qp_test_valid_20261225", "   ")
        assertNotNull(resultBlankLabel)
        assertNull(pairer.lastLabel)
    }

    @Test
    fun connectStoresConnectionAndFailureKeepsOldConnection() = runTest {
        val old = connection(libraryId = "lib_old", label = "旧设备")
        val store = InMemoryRemoteConnectionStore(old)
        val pairer = FakeWorkerPairer()
        val client = newClient(pairer = pairer)

        val ok = client.connect("http://10.0.2.2:18787/", "qp_test_valid_20261225", " 新设备 ", store)
        assertTrue(ok is ConnectResult.Connected)
        val connected = (ok as ConnectResult.Connected).connection
        assertEquals("http://10.0.2.2:18787", connected.baseUrl)
        assertEquals(RemoteTestFixtures.TOKEN, connected.token)
        assertEquals(RemoteTestFixtures.LIBRARY_ID, connected.libraryId)
        assertEquals("新设备", connected.label)
        assertEquals(fixedClock, connected.connectedAtMs)
        assertEquals(connected, store.read())
        assertFalse(ok.toString().contains(RemoteTestFixtures.TOKEN))

        // 配对失败不得覆盖旧连接。
        val previous = store.read()
        pairer.error = FfiException.Protocol("pair_used: 配对短码已被使用")
        val failed = client.connect(RemoteTestFixtures.BASE_URL, "qp_used", "Another", store)
        assertTrue(failed is ConnectResult.Failed)
        val failure = (failed as ConnectResult.Failed).failure
        assertEquals("pair_used", failure.code)
        assertEquals(previous, store.read())
        assertFalse(failed.toString().contains(RemoteTestFixtures.TOKEN))
    }

    @Test
    fun connectStoreWriteFailureReturnsFailedWithoutToken() = runTest {
        val old = connection(libraryId = "lib_old")
        val failingStore = object : RemoteConnectionStore {
            var current: RemoteConnection? = old
            override fun read(): RemoteConnection? = current
            override fun write(connection: RemoteConnection): Boolean = false
            override fun clear() {}
        }
        val client = newClient()
        val result = client.connect(RemoteTestFixtures.BASE_URL, "qp_test_valid_20261225", "Phone", failingStore)
        assertTrue(result is ConnectResult.Failed)
        val failure = (result as ConnectResult.Failed).failure
        assertEquals("store_failed", failure.code)
        assertEquals(old, failingStore.read())
        assertFalse((failure.message + failure.detail + failure.toString()).contains(RemoteTestFixtures.TOKEN))
    }

    @Test
    fun openSessionClosesPreviousSessionAndMapsOpenFailures() = runTest {
        val factoryCalls = mutableListOf<Triple<String, String, Int>>()
        val created = mutableListOf<FakeWorkerSession>()
        val client = newClient(sessionFactory = { baseUrl, token, timeoutMs ->
            factoryCalls += Triple(baseUrl, token, timeoutMs)
            FakeWorkerSession(itemsProvider = { emptyList() }).also { created += it }
        })
        val first = client.openSession(connection())
        assertEquals(1, factoryCalls.size)
        assertEquals(RemoteTestFixtures.BASE_URL, factoryCalls[0].first)
        assertEquals(RemoteTestFixtures.TOKEN, factoryCalls[0].second)
        assertEquals(WorkerRemoteClient.DEFAULT_TIMEOUT_MS, factoryCalls[0].third)
        assertTrue(first === created[0])

        val second = client.openSession(connection(baseUrl = "http://10.0.2.2:18787/"))
        assertTrue(second === created[1])
        assertEquals(2, factoryCalls.size)
        assertEquals("http://10.0.2.2:18787", factoryCalls[1].first)
        assertEquals(1, created[0].closeCalls)
        assertTrue(created[0].cancelCalls >= 1)

        // 空 token / 非法地址：不触碰工厂。
        try {
            client.openSession(connection(token = " "))
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        assertEquals(2, factoryCalls.size)

        // 原生库缺失降级为 Unavailable，且异常文案不含 token。
        val broken = newClient(sessionFactory = { _, _, _ -> throw UnsatisfiedLinkError("libfullfold_android_ffi.so missing") })
        try {
            broken.openSession(connection())
            fail("expected Unavailable")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Unavailable)
            assertFalse(e.message.orEmpty().contains(RemoteTestFixtures.TOKEN))
        }

        // cancel/close 转发且可重复调用。
        val beforeCancel = created[1].cancelCalls
        client.cancel()
        assertTrue(created[1].cancelCalls > beforeCancel)
        client.close()
        client.close()
        assertTrue(created[1].closeCalls >= 1)
        client.cancel()
    }

    @Test
    fun fetchPreviewVerifiesBytesAndCleansTempFiles() = runTest {
        val fixture = CatalogFixture()
        val item = fixture.item(1)
        val preview = item.preview!!
        val session = FakeWorkerSession(
            itemsProvider = { fixture.items },
            previewBytesProvider = { sha -> fixture.previewBytes[sha] },
        )
        val client = newClient(sessionFactory = { _, _, _ -> session })
        client.openSession(connection())
        val tempRoot = File(tempDir, "preview-tmp")

        val bytes = client.fetchPreview(item.id, preview, tempRoot)
        assertArrayEquals(fixture.bytesFor(1), bytes)
        assertEquals(1, session.previewCalls)
        assertEquals(preview.sha256, session.lastPreviewSha)
        assertEquals(preview.bytes, session.lastExpectedBytes)
        assertTrue(session.lastPreviewDestDir!!.startsWith(tempRoot.absolutePath))
        assertTrue(tempRoot.listFiles().orEmpty().isEmpty())

        // 篡改字节：哈希/长度不符必须拒绝，且清理临时目录。
        session.previewBytesProvider = { ByteArray(12) { 1 } }
        try {
            client.fetchPreview(item.id, preview, tempRoot)
            fail("expected Protocol")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Protocol)
        }
        assertTrue(tempRoot.listFiles().orEmpty().isEmpty())

        // FFI 标记 verified=false 必须拒绝。
        session.previewBytesProvider = { sha -> fixture.previewBytes[sha] }
        session.verifiedProvider = { false }
        try {
            client.fetchPreview(item.id, preview, tempRoot)
            fail("expected Protocol")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Protocol)
        }
        assertTrue(tempRoot.listFiles().orEmpty().isEmpty())

        // 底层 FFI 错误映射并脱敏。
        session.verifiedProvider = { true }
        session.failPreview = { FfiException.Network("preview failed qm_LEAK1234567890abcdef Bearer qm_LEAK1234567890abcdef") }
        try {
            client.fetchPreview(item.id, preview, tempRoot)
            fail("expected Network")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Network)
            assertFalse(e.message.orEmpty().contains("qm_LEAK1234567890abcdef"))
        }
        assertTrue(tempRoot.listFiles().orEmpty().isEmpty())

        // 非法预览引用与未开会话。
        try {
            client.fetchPreview(item.id, preview.copy(sha256 = "not-a-sha"), tempRoot)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        try {
            newClient().fetchPreview(item.id, preview, tempRoot)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        client.close()
    }

    @Test
    fun fetchItemContentMapsModelValidatesAndRedactsErrors() = runTest {
        val fixture = CatalogFixture()
        val item = fixture.item(61)
        val expected = RemoteTestFixtures.itemContent(item.id, item.title)
        val session = FakeWorkerSession(
            itemsProvider = { fixture.items },
            contentProvider = { id -> if (id == item.id) expected else null },
        )
        val client = newClient(sessionFactory = { _, _, _ -> session })
        client.openSession(connection())

        val content = client.fetchItemContent(item.id)
        assertEquals(expected, content)
        assertEquals(1, session.contentCalls)
        assertEquals(item.id, session.lastContentItemId)

        // 未开会话 / 非法 id：不触碰 FFI。
        try {
            newClient().fetchItemContent(item.id)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        listOf("", "../bad", "a/b", "a b").forEach { bad ->
            try {
                client.fetchItemContent(bad)
                fail("expected InvalidConfig for '$bad'")
            } catch (e: RemoteReadException) {
                assertTrue(e.error is RemoteReadError.InvalidConfig)
            }
        }
        assertEquals(1, session.contentCalls)

        // FFI 错误映射并脱敏。
        session.failContent = {
            FfiException.Network("fetch failed qm_LEAK1234567890abcdef Bearer qm_LEAK1234567890abcdef")
        }
        try {
            client.fetchItemContent(item.id)
            fail("expected Network")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Network)
            assertFalse(e.message.orEmpty().contains("qm_LEAK1234567890abcdef"))
        }
        session.failContent = { null }

        // 响应 itemId 与请求不符按协议错误拒绝。
        session.contentProvider = { expected.copy(itemId = "cap_other") }
        try {
            client.fetchItemContent(item.id)
            fail("expected Protocol")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Protocol)
        }
        client.close()
    }

    @Test
    fun fetchItemFileValidatesPathWritesUnderDestDirAndMapsErrors() = runTest {
        val itemId = RemoteTestFixtures.itemId(61)
        val hero = RemoteTestFixtures.heroBytes(itemId)
        val session = FakeWorkerSession(
            itemsProvider = { emptyList() },
            itemFileProvider = { id, path ->
                if (id == itemId && path == "files/inline/hero.png") hero else null
            },
        )
        val client = newClient(sessionFactory = { _, _, _ -> session })
        client.openSession(connection())
        val dest = File(tempDir, "item-file-dest")

        val fetched = client.fetchItemFile(itemId, "files/inline/hero.png", dest)
        assertEquals(itemId, fetched.itemId)
        assertEquals(itemId, session.lastItemFileItemId)
        assertEquals("files/inline/hero.png", session.lastItemFileRelativePath)
        assertEquals(dest.absolutePath, session.lastItemFileDestDir)
        assertEquals(LocalCacheStore.sha256Hex(hero).lowercase(), fetched.sha256)
        assertEquals(hero.size.toLong(), fetched.bytes)
        assertTrue(fetched.verified)
        val file = File(fetched.path)
        assertTrue(file.isFile)
        assertArrayEquals(hero, file.readBytes())
        assertEquals(1, session.itemFileCalls)

        // 非法相对路径与未开会话：在触碰 FFI 前拒绝。
        listOf(
            "",
            "files/",
            "files/../secret.png",
            "files/inline/../secret.png",
            "files\\inline\\hero.png",
            "files/inline/a:b.png",
            "/files/inline/hero.png",
            "other/inline/hero.png",
        ).forEach { bad ->
            try {
                client.fetchItemFile(itemId, bad, dest)
                fail("expected InvalidConfig for '$bad'")
            } catch (e: RemoteReadException) {
                assertTrue(e.error is RemoteReadError.InvalidConfig)
            }
        }
        try {
            client.fetchItemFile("../bad", "files/inline/hero.png", dest)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        try {
            newClient().fetchItemFile(itemId, "files/inline/hero.png", dest)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
        }
        assertEquals(1, session.itemFileCalls)

        // 服务端缺失映射 NotFound。
        try {
            client.fetchItemFile(itemId, "files/inline/missing.png", dest)
            fail("expected NotFound")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.NotFound)
        }

        // FFI 失败映射并脱敏。
        session.failItemFile = { _, _ ->
            FfiException.Network("file failed qm_LEAK1234567890abcdef Bearer qm_LEAK1234567890abcdef")
        }
        try {
            client.fetchItemFile(itemId, "files/inline/hero.png", dest)
            fail("expected Network")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Network)
            assertFalse(e.message.orEmpty().contains("qm_LEAK1234567890abcdef"))
        }
        client.close()
    }

    private suspend fun assertPairFailure(expectedCode: String, block: suspend () -> Unit) {
        try {
            block()
            fail("expected PairException($expectedCode)")
        } catch (e: PairException) {
            assertEquals(expectedCode, e.failure.code)
        }
    }
}
