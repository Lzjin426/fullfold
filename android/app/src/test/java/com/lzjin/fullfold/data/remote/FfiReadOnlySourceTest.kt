package com.lzjin.fullfold.data.remote

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import uniffi.fullfold_android_ffi.FfiException
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest

class FfiReadOnlySourceTest {

    private val validConfig = RemoteReadConfig()

    private class RecordingFacade(
        private val catalogResult: () -> RemoteCatalogPage = { samplePage() },
        private val mediaResult: (String, String) -> RemoteMediaFile = { id, dir -> sampleMedia(id, dir) },
        private val onFetch: (() -> Unit)? = null,
    ) : FfiSessionFacade {
        var catalogCalls = 0
        var mediaCalls = 0
        var cancelCalls = 0
        var closeCalls = 0
        override fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage {
            catalogCalls++
            onFetch?.invoke()
            return catalogResult()
        }

        override fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile {
            mediaCalls++
            return mediaResult(itemId, destDir)
        }

        override fun cancel() {
            cancelCalls++
        }

        override fun close() {
            closeCalls++
        }
    }

    @Test
    fun invalidConfigRejectedBeforeOpeningSession() = runTest {
        var opened = 0
        val source = FfiReadOnlySource(
            config = RemoteReadConfig(baseUrl = "ftp://bad", timeoutMs = 4000),
            factory = { opened++; RecordingFacade() },
            ioDispatcher = Dispatchers.Unconfined,
        )
        try {
            source.fetchCatalog(0, 2)
            fail("expected InvalidConfig")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.InvalidConfig)
            assertTrue(e.error.detail.contains("http"))
        }
        assertEquals(0, opened)

        val badTimeout = RemoteReadConfig(baseUrl = "http://10.0.2.2:8787", timeoutMs = 10)
        assertTrue(badTimeout.validate() is RemoteReadError.InvalidConfig)
        val badPrefix = RemoteReadConfig(prefix = "/sync")
        assertTrue(badPrefix.validate() is RemoteReadError.InvalidConfig)
        assertEquals(null, validConfig.validate())
    }

    @Test
    fun missingNativeLibraryDegradesToUnavailableWithoutCrash() = runTest {
        val source = FfiReadOnlySource(
            config = validConfig,
            factory = { throw UnsatisfiedLinkError("libfullfold_android_ffi.so not found") },
            ioDispatcher = Dispatchers.Unconfined,
        )
        try {
            source.fetchCatalog(0, 2)
            fail("expected Unavailable")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Unavailable)
            assertTrue(e.error.detail.contains("libfullfold_android_ffi.so"))
        }
        // cancel / close 在无会话时必须安全可调用。
        source.cancel()
        source.close()
    }

    @Test
    fun sessionOpenFailureDegradesToUnavailable() = runTest {
        val source = FfiReadOnlySource(
            config = validConfig,
            factory = { throw IllegalStateException("JNA init failed") },
            ioDispatcher = Dispatchers.Unconfined,
        )
        try {
            source.fetchMedia("item-1", "/tmp/out")
            fail("expected Unavailable")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Unavailable)
            assertTrue(e.error.detail.contains("JNA init failed"))
        }
    }

    @Test
    fun fetchCatalogAndMediaUseInjectedFacadeAndLazySession() = runTest {
        var opened = 0
        val facade = RecordingFacade()
        val source = FfiReadOnlySource(
            config = validConfig,
            factory = { opened++; facade },
            ioDispatcher = Dispatchers.Unconfined,
        )
        val page = source.fetchCatalog(0, 2)
        assertEquals(1, opened)
        assertEquals(2, page.items.size)
        assertTrue(page.items.all { it.verified })

        source.fetchMedia("item-1", "/tmp/out")
        assertEquals(1, opened)
        assertEquals(1, facade.catalogCalls)
        assertEquals(1, facade.mediaCalls)

        source.cancel()
        assertEquals(1, facade.cancelCalls)
        source.close()
        assertEquals(1, facade.closeCalls)

        // 关闭后可重新打开新会话。
        source.fetchCatalog(0, 2)
        assertEquals(2, opened)
        assertEquals(2, facade.catalogCalls)
    }

    @Test
    fun ffiExceptionVariantsMapToExactRemoteErrors() {
        val cases: List<Pair<FfiException, (RemoteReadError) -> Boolean>> = listOf(
            FfiException.NotFound("o/missing 404") to { it is RemoteReadError.NotFound && it.detail == "o/missing 404" },
            FfiException.Network("503 from server") to { it is RemoteReadError.Network && it.detail == "503 from server" },
            FfiException.TimedOut() to { it is RemoteReadError.Timeout },
            FfiException.Cancelled() to { it is RemoteReadError.Cancelled },
            FfiException.Protocol("hash mismatch") to { it is RemoteReadError.Protocol && it.detail == "hash mismatch" },
            FfiException.InvalidConfig("bad baseUrl") to { it is RemoteReadError.InvalidConfig && it.detail == "bad baseUrl" },
            FfiException.Io("disk full") to { it is RemoteReadError.Io && it.detail == "disk full" },
        )
        cases.forEach { (ffiError, predicate) ->
            val mapped = mapFfiException(ffiError)
            assertTrue("unexpected mapping for ${ffiError::class.simpleName}: $mapped", predicate(mapped))
        }
        assertEquals(7, cases.size)
    }

    @Test
    fun neutralFailureKindsMapAllEightVariantsIncludingUnavailable() {
        fun map(kind: FfiFailureKind, detail: String = "d") = RemoteReadErrorMapper.fromFfi(kind, detail)
        assertTrue(map(FfiFailureKind.NOT_FOUND, "a") is RemoteReadError.NotFound)
        assertTrue(map(FfiFailureKind.NETWORK, "b") is RemoteReadError.Network)
        assertTrue(map(FfiFailureKind.TIMEOUT, "c") is RemoteReadError.Timeout)
        assertTrue(map(FfiFailureKind.CANCELLED, "d") is RemoteReadError.Cancelled)
        assertTrue(map(FfiFailureKind.PROTOCOL, "e") is RemoteReadError.Protocol)
        assertTrue(map(FfiFailureKind.INVALID_CONFIG, "f") is RemoteReadError.InvalidConfig)
        assertTrue(map(FfiFailureKind.IO, "g") is RemoteReadError.Io)
        val unavailable = map(FfiFailureKind.UNAVAILABLE, "no .so")
        assertTrue(unavailable is RemoteReadError.Unavailable)
        assertEquals("no .so", unavailable.detail)
        assertEquals(8, FfiFailureKind.entries.size)
    }

    @Test
    fun throwableFallbacksMapToExpectedRemoteErrors() {
        assertTrue(RemoteReadErrorMapper.fromThrowable(UnsatisfiedLinkError("x")) is RemoteReadError.Unavailable)
        assertTrue(RemoteReadErrorMapper.fromThrowable(NoClassDefFoundError("x")) is RemoteReadError.Unavailable)
        assertTrue(RemoteReadErrorMapper.fromThrowable(ExceptionInInitializerError("x")) is RemoteReadError.Unavailable)
        assertTrue(RemoteReadErrorMapper.fromThrowable(java.net.SocketTimeoutException("t")) is RemoteReadError.Timeout)
        assertTrue(RemoteReadErrorMapper.fromThrowable(IllegalArgumentException("bad")) is RemoteReadError.InvalidConfig)
        assertTrue(RemoteReadErrorMapper.fromThrowable(java.io.IOException("io")) is RemoteReadError.Io)
        val wrapped = RemoteReadErrorMapper.fromThrowable(RemoteReadException(RemoteReadError.NotFound("n")))
        assertTrue(wrapped is RemoteReadError.NotFound)
    }

    @Test
    fun sessionErrorsArePropagatedUnchanged() = runTest {
        val source = FfiReadOnlySource(
            config = validConfig,
            factory = {
                RecordingFacade(
                    catalogResult = { throw RemoteReadException(RemoteReadError.Protocol("tampered tree")) },
                    mediaResult = { _, _ -> throw RemoteReadException(RemoteReadError.NotFound("no media")) },
                )
            },
            ioDispatcher = Dispatchers.Unconfined,
        )
        try {
            source.fetchCatalog(0, 2)
            fail("expected Protocol")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Protocol)
            assertEquals("tampered tree", e.error.detail)
        }
        try {
            source.fetchMedia("missing", "/tmp/out")
            fail("expected NotFound")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.NotFound)
        }
    }

    @Test
    fun unexpectedFacadeThrowableMapsToIo() = runTest {
        val source = FfiReadOnlySource(
            config = validConfig,
            factory = { RecordingFacade(catalogResult = { throw IllegalStateException("boom") }) },
            ioDispatcher = Dispatchers.Unconfined,
        )
        try {
            source.fetchCatalog(0, 2)
            fail("expected Io")
        } catch (e: RemoteReadException) {
            assertTrue(e.error is RemoteReadError.Io)
        }
    }

    @Test
    fun localFileVerifierChecksSha256AndByteCount() {
        val dir = Files.createTempDirectory("ffi-verify").toFile()
        try {
            val bytes = ByteArray(608) { index -> (index % 251).toByte() }
            val file = File(dir, "media.png")
            file.writeBytes(bytes)
            val sha = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
            assertTrue(LocalFileVerifier.verify(file.absolutePath, sha, bytes.size.toLong()))
            assertTrue(LocalFileVerifier.verify(file.absolutePath, sha.uppercase(), bytes.size.toLong()))
            assertFalse(LocalFileVerifier.verify(file.absolutePath, sha, bytes.size.toLong() + 1))
            assertFalse(LocalFileVerifier.verify(file.absolutePath, "0".repeat(64), bytes.size.toLong()))
            assertFalse(LocalFileVerifier.verify(File(dir, "absent.png").absolutePath, sha, bytes.size.toLong()))
        } finally {
            dir.deleteRecursively()
        }
    }

    companion object {
        fun samplePage(offset: Int = 0, itemsTotal: Int = 5): RemoteCatalogPage = RemoteCatalogPage(
            headSeq = 1,
            headId = "head-1",
            commitSha = "cb0ba5ca00000000",
            treeSha = "8a747eac00000000",
            entriesTotal = 5,
            itemsTotal = itemsTotal,
            offset = offset,
            pageSize = 2,
            items = listOf(
                RemoteCatalogItem("item-1", "第一条", "image", "https://example.test/1", "2026/1/item-1/item.json", "a".repeat(64), 500, true),
                RemoteCatalogItem("item-2", "第二条", "clip", null, "2026/1/item-2/item.json", "b".repeat(64), 640, true),
            ),
            requests = 5,
            elapsedMs = 120,
        )

        fun sampleMedia(itemId: String, destDir: String, sha: String = "c".repeat(64), bytes: Long = 608): RemoteMediaFile =
            RemoteMediaFile(
                itemId = itemId,
                path = "$destDir/$itemId.png",
                sha256 = sha,
                bytes = bytes,
                mime = "image/png",
                verified = true,
                requests = 2,
                elapsedMs = 40,
            )
    }
}
