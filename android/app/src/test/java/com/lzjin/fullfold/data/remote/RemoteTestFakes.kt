package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.cache.LocalCacheStore
import java.io.File

/** 100% 合成的 M3 catalog 夹具（id 严格升序，120 条：60 image / 36 article / 24 video）。 */
internal object RemoteTestFixtures {

    const val LIBRARY_ID = "lib_test"
    const val BASE_URL = "http://10.0.2.2:18787"
    const val TOKEN = "qm_synthetic_repo_token_abcdef123456"
    const val FIXED_CLOCK = 1_766_700_000_000L

    const val DAY_MS = 86_400_000L
    const val BASE_ADDED_AT_MS = 1_766_000_000_000L

    /** 8 条回收站：图库 6（5/11/25/41/50/101），剪藏 2（65/75）。 */
    val DELETED_INDICES: Set<Int> = setOf(5, 11, 25, 41, 50, 65, 75, 101)

    fun itemId(i: Int): String = "cap_m3mock_%06d".format(i)

    fun indexOfId(itemId: String): Int = itemId.substringAfterLast('_').toInt()

    fun itemKind(i: Int): String = when {
        i <= 60 -> "image"
        i <= 96 -> "article"
        else -> "video"
    }

    fun itemStatus(i: Int): String = when ((i - 1) % 3) {
        0 -> "inbox"
        1 -> "filed"
        else -> "archived"
    }

    fun previewFormat(i: Int): String = when (itemKind(i)) {
        "image" -> if (i % 2 == 0) "webp" else "png"
        "video" -> "jpeg"
        else -> ""
    }

    fun previewBytes(i: Int): ByteArray =
        ByteArray(128 + (i % 5) * 10) { idx -> ((i * 7 + idx * 13) and 0xFF).toByte() }

    fun previewOf(i: Int): RemoteMobilePreview? {
        if (itemKind(i) == "article") return null
        val bytes = previewBytes(i)
        return RemoteMobilePreview(
            sha256 = LocalCacheStore.sha256Hex(bytes).lowercase(),
            bytes = bytes.size.toLong(),
            w = 256,
            h = 192,
            format = previewFormat(i),
        )
    }

    fun buildItem(
        i: Int,
        addedAtMs: Long = BASE_ADDED_AT_MS + i * DAY_MS,
        updatedAtMs: Long = addedAtMs,
        preview: RemoteMobilePreview? = previewOf(i),
        title: String = "合成条目$i-${itemKind(i)}",
    ): RemoteMobileCatalogItem {
        val kind = itemKind(i)
        // 文件夹与状态同节奏：inbox→alpha、filed→beta+gamma、archived→gamma，便于验证筛选一致性。
        val folders = when ((i - 1) % 3) {
            0 -> listOf("fld_alpha")
            1 -> listOf("fld_beta", "fld_gamma")
            else -> listOf("fld_gamma")
        }
        val tags = when (kind) {
            "image" -> if (i % 2 == 0) listOf("建筑", "蓝色") else listOf("建筑")
            "article" -> if (i % 2 == 0) listOf("整理", "数字") else listOf("整理")
            else -> listOf("视频", "光影")
        }
        val contentSha = LocalCacheStore.sha256Hex(ByteArray(64) { idx -> ((i + idx) and 0xFF).toByte() }).lowercase()
        return RemoteMobileCatalogItem(
            id = itemId(i),
            kind = kind,
            title = title,
            folders = folders,
            tags = tags,
            status = itemStatus(i),
            deleted = i in DELETED_INDICES,
            addedAtMs = addedAtMs,
            updatedAtMs = updatedAtMs,
            bytes = 1_000L + i,
            sha256 = if (kind == "article" && i % 2 == 0) null else contentSha,
            contentSha256 = if (kind == "video") contentSha else null,
            preview = preview,
        )
    }

    fun buildCatalog(count: Int = 120): List<RemoteMobileCatalogItem> = (1..count).map { buildItem(it) }

    fun contentMd(itemId: String, title: String): String = buildString {
        appendLine("# $title")
        appendLine()
        appendLine("这是 $itemId 的正文第一段：中文与 English 混排。")
        appendLine()
        appendLine("![配图](files/inline/hero.png)")
        appendLine()
        appendLine("## 第一节 · 小节")
        appendLine()
        appendLine("第二段（$itemId）：保留原文与条目编号。")
    }

    fun itemContent(
        itemId: String,
        title: String,
        contentMd: String = contentMd(itemId, title),
        files: List<RemoteMobileItemFile> = listOf(
            RemoteMobileItemFile(
                path = "files/content.md",
                sha256 = LocalCacheStore.sha256Hex(contentMd.toByteArray(Charsets.UTF_8)).lowercase(),
                bytes = contentMd.toByteArray(Charsets.UTF_8).size.toLong(),
            ),
            RemoteMobileItemFile(
                path = "files/inline/hero.png",
                sha256 = LocalCacheStore.sha256Hex(heroBytes(itemId)).lowercase(),
                bytes = heroBytes(itemId).size.toLong(),
            ),
        ),
    ): RemoteMobileItemContent {
        val bytes = contentMd.toByteArray(Charsets.UTF_8)
        return RemoteMobileItemContent(
            itemId = itemId,
            title = title,
            kind = "article",
            contentMd = contentMd,
            contentSha256 = LocalCacheStore.sha256Hex(bytes).lowercase(),
            contentBytes = bytes.size.toLong(),
            files = files,
        )
    }

    fun heroBytes(itemId: String): ByteArray =
        ByteArray(64) { idx -> ((itemId.hashCode() shr (idx % 4)) + idx).toByte() }

    fun fallbackItem(id: String, kind: String, title: String, bytes: Long = 321L): RemoteMobileCatalogItem =
        RemoteMobileCatalogItem(
            id = id,
            kind = kind,
            title = title,
            folders = emptyList(),
            tags = emptyList(),
            status = "filed",
            deleted = false,
            addedAtMs = 0L,
            updatedAtMs = 0L,
            bytes = bytes,
            sha256 = LocalCacheStore.sha256Hex("fallback-$id".toByteArray()).lowercase(),
            contentSha256 = null,
            preview = null,
        )
}

internal class CatalogFixture(count: Int = 120) {
    val items: List<RemoteMobileCatalogItem> = RemoteTestFixtures.buildCatalog(count)
    val previewBytes: MutableMap<String, ByteArray> = buildMap {
        items.forEach { item ->
            item.preview?.let { put(it.sha256, RemoteTestFixtures.previewBytes(RemoteTestFixtures.indexOfId(item.id))) }
        }
    }.toMutableMap()

    fun item(i: Int): RemoteMobileCatalogItem = items[i - 1]

    fun bytesFor(i: Int): ByteArray = previewBytes.getValue(item(i).preview!!.sha256)
}

/** 可编程 fake 会话：分页按 offset/pageSize 切片；预览写临时文件并返回元信息。 */
internal class FakeWorkerSession(
    @Volatile var itemsProvider: () -> List<RemoteMobileCatalogItem>,
    @Volatile var previewBytesProvider: (String) -> ByteArray? = { null },
    @Volatile var modeProvider: () -> String = { MODE_CATALOG },
    @Volatile var libraryIdProvider: () -> String? = { RemoteTestFixtures.LIBRARY_ID },
    @Volatile var verifiedProvider: () -> Boolean = { true },
    @Volatile var failCatalog: (Int) -> Throwable? = { null },
    @Volatile var failPreview: (String) -> Throwable? = { null },
    @Volatile var contentProvider: (String) -> RemoteMobileItemContent? = { null },
    @Volatile var failContent: (String) -> Throwable? = { null },
    @Volatile var itemFileProvider: (String, String) -> ByteArray? = { _, _ -> null },
    @Volatile var failItemFile: (String, String) -> Throwable? = { _, _ -> null },
) : WorkerSessionFacade {
    var catalogCalls = 0
    val requestedOffsets = mutableListOf<Int>()
    var previewCalls = 0
    var contentCalls = 0
    var itemFileCalls = 0
    var cancelCalls = 0
    var closeCalls = 0
    var lastPreviewDestDir: String? = null
    var lastPreviewSha: String? = null
    var lastExpectedBytes: Long? = null
    var lastContentItemId: String? = null
    var lastItemFileItemId: String? = null
    var lastItemFileRelativePath: String? = null
    var lastItemFileDestDir: String? = null

    override fun fetchMobileCatalog(offset: Int, pageSize: Int): RemoteMobileCatalogPage {
        catalogCalls++
        requestedOffsets += offset
        failCatalog(offset)?.let { throw it }
        val all = itemsProvider()
        val total = all.size
        val items = if (offset in 0 until total) {
            all.subList(offset, minOf(offset + pageSize, total))
        } else {
            emptyList()
        }
        return RemoteMobileCatalogPage(
            mode = modeProvider(),
            libraryId = libraryIdProvider(),
            offset = offset,
            pageSize = pageSize.coerceIn(1, 20),
            itemsTotal = total,
            items = items,
            requests = catalogCalls,
            elapsedMs = 1L,
        )
    }

    override fun fetchPreview(previewSha256: String, expectedBytes: Long, destDir: String): RemotePreviewFile {
        previewCalls++
        lastPreviewDestDir = destDir
        lastPreviewSha = previewSha256
        lastExpectedBytes = expectedBytes
        failPreview(previewSha256)?.let { throw it }
        val bytes = previewBytesProvider(previewSha256) ?: ByteArray(0)
        val file = File(destDir, "preview_$previewSha256")
        file.parentFile?.mkdirs()
        file.writeBytes(bytes)
        return RemotePreviewFile(
            itemId = "preview_$previewSha256",
            path = file.absolutePath,
            sha256 = previewSha256,
            bytes = bytes.size.toLong(),
            mime = "image/png",
            verified = verifiedProvider(),
            requests = previewCalls,
            elapsedMs = 1L,
        )
    }

    override fun fetchItemContent(itemId: String): RemoteMobileItemContent {
        contentCalls++
        lastContentItemId = itemId
        failContent(itemId)?.let { throw it }
        return contentProvider(itemId)
            ?: throw RemoteReadException(RemoteReadError.NotFound("item content unavailable"))
    }

    override fun fetchItemFile(itemId: String, relativePath: String, destDir: String): RemoteMediaFile {
        itemFileCalls++
        lastItemFileItemId = itemId
        lastItemFileRelativePath = relativePath
        lastItemFileDestDir = destDir
        failItemFile(itemId, relativePath)?.let { throw it }
        val bytes = itemFileProvider(itemId, relativePath)
            ?: throw RemoteReadException(RemoteReadError.NotFound("item file unavailable"))
        val file = File(File(destDir, itemId), relativePath)
        file.parentFile?.mkdirs()
        file.writeBytes(bytes)
        return RemoteMediaFile(
            itemId = itemId,
            path = file.absolutePath,
            sha256 = LocalCacheStore.sha256Hex(bytes).lowercase(),
            bytes = bytes.size.toLong(),
            mime = "image/png",
            verified = verifiedProvider(),
            requests = itemFileCalls,
            elapsedMs = 1L,
        )
    }

    override fun cancel() {
        cancelCalls++
    }

    override fun close() {
        closeCalls++
    }
}

internal class FakeWorkerPairer(
    @Volatile var result: () -> MobilePairResult = {
        MobilePairResult(
            token = RemoteTestFixtures.TOKEN,
            tokenId = "mt_synthetic_id_1234567890",
            scope = "read",
            libraryId = RemoteTestFixtures.LIBRARY_ID,
            createdAtMs = RemoteTestFixtures.FIXED_CLOCK,
        )
    },
    @Volatile var error: Throwable? = null,
) : WorkerPairer {
    var calls = 0
    var lastBaseUrl: String? = null
    var lastCode: String? = null
    var lastLabel: String? = null
    var lastTimeoutMs: Int? = null

    override fun pair(baseUrl: String, code: String, label: String?, timeoutMs: Int): MobilePairResult {
        calls++
        lastBaseUrl = baseUrl
        lastCode = code
        lastLabel = label
        lastTimeoutMs = timeoutMs
        error?.let { throw it }
        return result()
    }
}
