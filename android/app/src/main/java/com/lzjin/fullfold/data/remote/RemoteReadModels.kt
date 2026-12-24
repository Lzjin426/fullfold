package com.lzjin.fullfold.data.remote

import java.io.Closeable
import java.io.IOException
import java.net.SocketTimeoutException
import java.security.MessageDigest
import java.io.File

/**
 * 远端只读数据源契约（预集成，M3 前可替换）。
 *
 * 边界：
 * - **只读**：仅 `fetchCatalog`（已校验提交上的分页目录）与 `fetchMedia`（按条目校验并落盘媒体），
 *   不提供写入、上传、删除或同步触发；实现不得读写本机真实图库或正式配置。
 * - **不依赖真实云端**：当前唯一实现 [FfiReadOnlySource] 仅连接本地只读测试服务
 *   （默认 `http://10.0.2.2:8787`，`/sync` 前缀）；模型/接口不暴露 UniFFI 类型。
 * - **可替换**：M3 协议到位后以真实云端只读适配器实现同一接口，UI/控制器无需改动。
 * - 模型与错误全部为纯 Kotlin，可在 JVM 单测中直接构造，无需 `.so` 或 Android 运行时。
 */

/** 只读连接配置；`timeoutMs` 为单请求超时（与 Rust 侧 50–120000 约束一致）。 */
data class RemoteReadConfig(
    val baseUrl: String = DEFAULT_BASE_URL,
    val prefix: String = DEFAULT_PREFIX,
    val timeoutMs: Int = DEFAULT_TIMEOUT_MS,
) {
    /** 纯 Kotlin 校验；非法配置在触碰 FFI 前即返回 [RemoteReadError.InvalidConfig]。 */
    fun validate(): RemoteReadError.InvalidConfig? {
        if (!baseUrl.startsWith("http://") && !baseUrl.startsWith("https://")) {
            return RemoteReadError.InvalidConfig("baseUrl must start with http:// or https://: $baseUrl")
        }
        if (timeoutMs !in MIN_TIMEOUT_MS..MAX_TIMEOUT_MS) {
            return RemoteReadError.InvalidConfig("timeoutMs must be $MIN_TIMEOUT_MS..$MAX_TIMEOUT_MS: $timeoutMs")
        }
        if (prefix.any { it.isWhitespace() } || prefix.startsWith("/")) {
            return RemoteReadError.InvalidConfig("prefix must be relative without leading slash or whitespace: '$prefix'")
        }
        return null
    }

    companion object {
        const val DEFAULT_BASE_URL = "http://10.0.2.2:8787"
        const val DEFAULT_PREFIX = "sync"
        const val DEFAULT_TIMEOUT_MS = 4000
        const val MIN_TIMEOUT_MS = 50
        const val MAX_TIMEOUT_MS = 120_000

        /** 目录页大小默认 2（5 条样本至少 3 页，便于验证分页）；硬上限 20（与 Rust 侧一致）。 */
        const val DEFAULT_PAGE_SIZE = 2
        const val MAX_PAGE_SIZE = 20

        /** 本地测试服务的特殊 prefix：慢响应 / 挂起 / 缺对象。 */
        const val TEST_CANCEL_PREFIX = "slow"
        const val TEST_TIMEOUT_PREFIX = "stall"
        const val TEST_ERROR_PREFIX = "missing"
        const val TEST_TIMEOUT_MS = 600
        const val CANCEL_TEST_DELAY_MS = 150L
    }
}

/** 已按对象键与哈希校验的目录条目摘要（只来自校验通过的 `item.json`）。 */
data class RemoteCatalogItem(
    val id: String,
    val title: String,
    val kind: String,
    val sourceUrl: String?,
    val itemPath: String,
    val itemSha256: String,
    val itemBytes: Long,
    val verified: Boolean,
)

/** 一页目录：`head → commit → tree → item.json` 校验结果与本次调用统计。 */
data class RemoteCatalogPage(
    val headSeq: Long,
    val headId: String,
    val commitSha: String,
    val treeSha: String,
    val entriesTotal: Int,
    val itemsTotal: Int,
    val offset: Int,
    val pageSize: Int,
    val items: List<RemoteCatalogItem>,
    val requests: Int,
    val elapsedMs: Long,
)

/** 校验并落盘的媒体文件元数据；[verified] 为 Rust 侧整文件 SHA-256 校验结果。 */
data class RemoteMediaFile(
    val itemId: String,
    val path: String,
    val sha256: String,
    val bytes: Long,
    val mime: String,
    val verified: Boolean,
    val requests: Int,
    val elapsedMs: Long,
)

/** 远端只读错误（纯 Kotlin，保留可展示的 [detail]）。 */
sealed interface RemoteReadError {
    val detail: String

    data class NotFound(override val detail: String) : RemoteReadError
    data class Network(override val detail: String) : RemoteReadError
    data class Timeout(override val detail: String) : RemoteReadError
    data class Cancelled(override val detail: String = "cancelled") : RemoteReadError
    data class Protocol(override val detail: String) : RemoteReadError
    data class InvalidConfig(override val detail: String) : RemoteReadError
    data class Io(override val detail: String) : RemoteReadError
    data class Unavailable(override val detail: String) : RemoteReadError
}

/** 携带 [RemoteReadError] 的异常，数据源统一抛出它。 */
class RemoteReadException(val error: RemoteReadError) : Exception("${error::class.simpleName}: ${error.detail}")

/** UniFFI 错误变体的中立分类，供纯 JVM 单测覆盖全部映射（真实绑定在 Facade 中做 when 映射）。 */
enum class FfiFailureKind { NOT_FOUND, NETWORK, TIMEOUT, CANCELLED, PROTOCOL, INVALID_CONFIG, IO, UNAVAILABLE }

object RemoteReadErrorMapper {
    fun fromFfi(kind: FfiFailureKind, detail: String): RemoteReadError = when (kind) {
        FfiFailureKind.NOT_FOUND -> RemoteReadError.NotFound(detail)
        FfiFailureKind.NETWORK -> RemoteReadError.Network(detail)
        FfiFailureKind.TIMEOUT -> RemoteReadError.Timeout(detail)
        FfiFailureKind.CANCELLED -> RemoteReadError.Cancelled(detail)
        FfiFailureKind.PROTOCOL -> RemoteReadError.Protocol(detail)
        FfiFailureKind.INVALID_CONFIG -> RemoteReadError.InvalidConfig(detail)
        FfiFailureKind.IO -> RemoteReadError.Io(detail)
        FfiFailureKind.UNAVAILABLE -> RemoteReadError.Unavailable(detail)
    }

    /** 非 FFI 异常（JNA/原生库加载失败、IO、协程取消等）的兜底映射。 */
    fun fromThrowable(error: Throwable): RemoteReadError = when (error) {
        is RemoteReadException -> error.error
        is UnsatisfiedLinkError -> RemoteReadError.Unavailable(nativeDetail(error))
        is NoClassDefFoundError -> RemoteReadError.Unavailable(nativeDetail(error))
        is ExceptionInInitializerError -> RemoteReadError.Unavailable(nativeDetail(error))
        is LinkageError -> RemoteReadError.Unavailable(nativeDetail(error))
        is SocketTimeoutException -> RemoteReadError.Timeout(error.message ?: "socket timeout")
        is IllegalArgumentException -> RemoteReadError.InvalidConfig(error.message ?: "invalid argument")
        is IOException -> RemoteReadError.Io(error.message ?: "io error")
        else -> RemoteReadError.Io("unexpected: ${error::class.java.simpleName}: ${error.message ?: ""}")
    }

    private fun nativeDetail(error: Throwable): String =
        "native library unavailable: ${error::class.java.simpleName}: ${error.message ?: ""}".trim()
}

/** 远端只读数据源（控制器与 UI 只依赖此接口）。 */
interface RemoteReadOnlySource : Closeable {
    val config: RemoteReadConfig

    /** 读取已校验提交上的一页目录（首次调用绑定 head/commit/tree）。失败抛 [RemoteReadException]。 */
    suspend fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage

    /** 校验并把媒体原子落盘到 [destDir]，返回路径与小元数据。失败抛 [RemoteReadException]。 */
    suspend fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile

    /** 协作式取消当前在途请求（不阻塞；在途 HTTP 返回后丢弃结果）。 */
    fun cancel()

    /** 释放 Rust 会话句柄；可重复调用。 */
    override fun close()
}

/** 本地文件 SHA-256/字节数复核（不依赖 Android，用于 JVM 单测与「返回并校验 sha」）。 */
object LocalFileVerifier {
    fun verify(path: String, expectedSha256: String, expectedBytes: Long): Boolean {
        val file = File(path)
        if (!file.isFile || file.length() != expectedBytes) return false
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(16 * 1024)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                digest.update(buffer, 0, read)
            }
        }
        val actual = digest.digest().joinToString("") { byte -> "%02x".format(byte) }
        return actual == expectedSha256.lowercase()
    }
}
