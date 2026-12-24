package com.lzjin.fullfold.data.remote

import uniffi.fullfold_android_ffi.FfiException
import uniffi.fullfold_android_ffi.ItemSummary
import uniffi.fullfold_android_ffi.MobileCatalogItem
import uniffi.fullfold_android_ffi.MobileCatalogPage
import uniffi.fullfold_android_ffi.MobilePreview
import uniffi.fullfold_android_ffi.ReadConfig
import uniffi.fullfold_android_ffi.ReadSession
import uniffi.fullfold_android_ffi.pairMobile as ffiPairMobile

/** 预览引用（纯 Kotlin，不暴露 UniFFI 类型）。 */
data class RemoteMobilePreview(
    val sha256: String,
    val bytes: Long,
    val w: Int,
    val h: Int,
    val format: String,
)

/** catalog / tree_fallback 统一条目形态；tree_fallback 仅填 id/title/kind/bytes/sha256 最小元数据。 */
data class RemoteMobileCatalogItem(
    val id: String,
    val kind: String,
    val title: String,
    val folders: List<String>,
    val tags: List<String>,
    val status: String,
    val deleted: Boolean,
    val addedAtMs: Long,
    val updatedAtMs: Long,
    val bytes: Long,
    val sha256: String?,
    val contentSha256: String?,
    val preview: RemoteMobilePreview?,
)

data class RemoteMobileCatalogPage(
    /** `"catalog"` 或 `"tree_fallback"`。 */
    val mode: String,
    val libraryId: String?,
    val offset: Int,
    val pageSize: Int,
    val itemsTotal: Int,
    val items: List<RemoteMobileCatalogItem>,
    val requests: Int,
    val elapsedMs: Long,
)

/** 已校验落盘的预览文件；[verified] 为 Rust 侧整文件 SHA-256 校验结果。 */
data class RemotePreviewFile(
    val itemId: String,
    val path: String,
    val sha256: String,
    val bytes: Long,
    val mime: String,
    val verified: Boolean,
    val requests: Int,
    val elapsedMs: Long,
)

/** 条目目录 `files/` 下的文件元数据（纯 Kotlin，路径相对条目目录，如 `files/inline/a.png`）。 */
data class RemoteMobileItemFile(
    val path: String,
    val sha256: String,
    val bytes: Long,
)

/** 条目正文与文件清单（纯 Kotlin；`contentMd` 为 UTF-8 Markdown，`files` 含 `files/content.md`）。 */
data class RemoteMobileItemContent(
    val itemId: String,
    val title: String,
    val kind: String,
    val contentMd: String,
    val contentSha256: String,
    val contentBytes: Long,
    val files: List<RemoteMobileItemFile>,
)

/**
 * Worker 只读会话门面（纯 Kotlin）：让 [WorkerRemoteClient] 与 [RemoteLibraryRepository] 不直接依赖 UniFFI，
 * JVM 单测注入 fake；所有方法为阻塞调用，由调用方切到 IO 线程。
 */
interface WorkerSessionFacade : AutoCloseable {
    fun fetchMobileCatalog(offset: Int, pageSize: Int): RemoteMobileCatalogPage

    /** 按内容哈希读取校验预览并落盘到 [destDir]；失败抛 [RemoteReadException]。 */
    fun fetchPreview(previewSha256: String, expectedBytes: Long, destDir: String): RemotePreviewFile

    /** 按需读取条目正文与 `files/` 清单（只读，不写盘）；失败抛 [RemoteReadException]。 */
    fun fetchItemContent(itemId: String): RemoteMobileItemContent

    /** 按需下载并校验条目 `files/` 下文件到 `destDir/<itemId>/<relativePath>`；失败抛 [RemoteReadException]。 */
    fun fetchItemFile(itemId: String, relativePath: String, destDir: String): RemoteMediaFile

    fun cancel()

    override fun close()
}

/** 会话工厂；默认 [UniffiWorkerSessionFactory]，测试注入 fake。 */
fun interface WorkerSessionFactory {
    /** 以 `worker_v1` 风格打开会话；`.so` 缺失等加载失败抛 [RemoteReadException]。 */
    fun open(baseUrl: String, token: String, timeoutMs: Int): WorkerSessionFacade
}

/** 配对调用抽象：隔离顶层 UniFFI `pairMobile`，使 JVM 单测可覆盖全部错误映射。 */
fun interface WorkerPairer {
    fun pair(baseUrl: String, code: String, label: String?, timeoutMs: Int): MobilePairResult
}

/** 真实 UniFFI 适配：`worker_v1` + `Authorization: Bearer qm_...`，不暴露 token 到模型字符串。 */
object UniffiWorkerSessionFactory : WorkerSessionFactory {
    override fun open(baseUrl: String, token: String, timeoutMs: Int): WorkerSessionFacade {
        if (baseUrl.isBlank() || token.isBlank()) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("baseUrl and token are required"))
        }
        if (timeoutMs !in RemoteReadConfig.MIN_TIMEOUT_MS..RemoteReadConfig.MAX_TIMEOUT_MS) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("timeoutMs out of range: $timeoutMs"))
        }
        return try {
            UniffiWorkerSessionFacade(baseUrl, token, timeoutMs)
        } catch (e: RemoteReadException) {
            throw e
        } catch (e: Throwable) {
            throw RemoteReadException(RemoteReadErrorMapper.fromThrowable(e))
        }
    }
}

/** 包装 UniFFI [ReadSession]（`ReadConfig(..., authToken=token, apiStyle="worker_v1")`）。 */
class UniffiWorkerSessionFacade(
    baseUrl: String,
    token: String,
    timeoutMs: Int,
) : WorkerSessionFacade {

    private val session: ReadSession = try {
        ReadSession(ReadConfig(baseUrl, "", timeoutMs.toUInt(), token, "worker_v1"))
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchMobileCatalog(offset: Int, pageSize: Int): RemoteMobileCatalogPage = try {
        session.fetchMobileCatalog(offset.toUInt(), pageSize.toUInt()).toModel()
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchPreview(previewSha256: String, expectedBytes: Long, destDir: String): RemotePreviewFile = try {
        if (expectedBytes < 0L) throw RemoteReadException(RemoteReadError.InvalidConfig("expectedBytes must be >= 0"))
        session.fetchPreview(previewSha256, expectedBytes.toULong(), destDir).toPreviewModel()
    } catch (e: RemoteReadException) {
        throw e
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchItemContent(itemId: String): RemoteMobileItemContent = try {
        if (!RemoteAssetUri.isSafeItemId(itemId)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid itemId"))
        }
        session.fetchItemContent(itemId).toModel()
    } catch (e: RemoteReadException) {
        throw e
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchItemFile(itemId: String, relativePath: String, destDir: String): RemoteMediaFile = try {
        if (!RemoteAssetUri.isSafeItemId(itemId)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid itemId"))
        }
        if (!RemoteAssetUri.isSafeItemRelativePath(relativePath)) {
            throw RemoteReadException(RemoteReadError.InvalidConfig("invalid relativePath"))
        }
        if (destDir.isBlank()) throw RemoteReadException(RemoteReadError.InvalidConfig("missing destDir"))
        session.fetchItemFile(itemId, relativePath, destDir).toMediaFileModel()
    } catch (e: RemoteReadException) {
        throw e
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun cancel() {
        runCatching { session.cancel() }
    }

    override fun close() {
        runCatching { session.close() }
    }
}

/** 纯 Kotlin 配对结果（字段与 UniFFI `MobilePairResult` 对齐；`token` 已脱敏 toString）。 */
data class MobilePairResult(
    val token: String,
    val tokenId: String,
    val scope: String,
    val libraryId: String,
    val createdAtMs: Long,
) {
    override fun toString(): String =
        "MobilePairResult(token=<redacted>, tokenId=$tokenId, scope=$scope, " +
            "libraryId=$libraryId, createdAtMs=$createdAtMs)"
}

/** 真实 UniFFI 配对适配：调用 `pairMobile(baseUrl, code, label, timeoutMs)`。 */
object UniffiWorkerPairer : WorkerPairer {
    override fun pair(baseUrl: String, code: String, label: String?, timeoutMs: Int): MobilePairResult {
        val result = ffiPairMobile(baseUrl, code, label, timeoutMs.toUInt())
        return MobilePairResult(
            token = result.token,
            tokenId = result.tokenId,
            scope = result.scope,
            libraryId = result.libraryId,
            createdAtMs = result.createdAtMs,
        )
    }
}

private fun MobileCatalogPage.toModel(): RemoteMobileCatalogPage {
    val mappedItems = if (mode == MODE_TREE_FALLBACK) {
        treePage?.items.orEmpty().map(ItemSummary::toFallbackItem)
    } else {
        items.map(MobileCatalogItem::toModel)
    }
    return RemoteMobileCatalogPage(
        mode = mode,
        libraryId = libraryId,
        offset = offset.toInt(),
        pageSize = pageSize.toInt(),
        itemsTotal = itemsTotal.toInt(),
        items = mappedItems,
        requests = requests.toInt(),
        elapsedMs = elapsedMs.toLong(),
    )
}

private fun MobileCatalogItem.toModel(): RemoteMobileCatalogItem = RemoteMobileCatalogItem(
    id = id,
    kind = kind,
    title = title,
    folders = folders,
    tags = tags,
    status = status,
    deleted = deleted,
    addedAtMs = addedAtMs,
    updatedAtMs = updatedAtMs,
    bytes = bytes,
    sha256 = sha256,
    contentSha256 = contentSha256,
    preview = preview?.toModel(),
)

private fun MobilePreview.toModel(): RemoteMobilePreview = RemoteMobilePreview(
    sha256 = sha256,
    bytes = bytes,
    w = w.toInt(),
    h = h.toInt(),
    format = format,
)

private fun ItemSummary.toFallbackItem(): RemoteMobileCatalogItem = RemoteMobileCatalogItem(
    id = id,
    kind = kind,
    title = title,
    folders = emptyList(),
    tags = emptyList(),
    status = FALLBACK_STATUS_FILED,
    deleted = false,
    addedAtMs = 0L,
    updatedAtMs = 0L,
    bytes = itemBytes.toLong(),
    sha256 = itemSha256,
    contentSha256 = null,
    preview = null,
)

private fun uniffi.fullfold_android_ffi.MobileItemFile.toModel(): RemoteMobileItemFile = RemoteMobileItemFile(
    path = path,
    sha256 = sha256,
    bytes = bytes.toLong(),
)

private fun uniffi.fullfold_android_ffi.MobileItemContent.toModel(): RemoteMobileItemContent =
    RemoteMobileItemContent(
        itemId = itemId,
        title = title,
        kind = kind,
        contentMd = contentMd,
        contentSha256 = contentSha256,
        contentBytes = contentBytes.toLong(),
        files = files.map { it.toModel() },
    )

private fun uniffi.fullfold_android_ffi.MediaFile.toMediaFileModel(): RemoteMediaFile = RemoteMediaFile(
    itemId = itemId,
    path = path,
    sha256 = sha256,
    bytes = bytes.toLong(),
    mime = mime,
    verified = verified,
    requests = requests.toInt(),
    elapsedMs = elapsedMs.toLong(),
)

private fun uniffi.fullfold_android_ffi.MediaFile.toPreviewModel(): RemotePreviewFile = RemotePreviewFile(
    itemId = itemId,
    path = path,
    sha256 = sha256,
    bytes = bytes.toLong(),
    mime = mime,
    verified = verified,
    requests = requests.toInt(),
    elapsedMs = elapsedMs.toLong(),
)

internal const val MODE_CATALOG = "catalog"
internal const val MODE_TREE_FALLBACK = "tree_fallback"
private const val FALLBACK_STATUS_FILED = "filed"
