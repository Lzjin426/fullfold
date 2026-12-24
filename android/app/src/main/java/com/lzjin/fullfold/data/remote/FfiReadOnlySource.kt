package com.lzjin.fullfold.data.remote

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.fullfold_android_ffi.CatalogPage
import uniffi.fullfold_android_ffi.FfiException
import uniffi.fullfold_android_ffi.ItemSummary
import uniffi.fullfold_android_ffi.MediaFile
import uniffi.fullfold_android_ffi.ReadConfig
import uniffi.fullfold_android_ffi.ReadSession

/**
 * 会话门面：让 [FfiReadOnlySource] 与控制器不直接依赖 UniFFI 类型，JVM 单测注入 fake。
 * 真实实现 [UniffiSessionFacade] 只在首次 open 时触碰 JNA/`libfullfold_android_ffi.so`。
 */
interface FfiSessionFacade : AutoCloseable {
    fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage
    fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile
    fun cancel()
    override fun close()
}

/** 会话工厂；默认 [UniffiSessionFactory]，测试注入 fake。 */
fun interface FfiSessionFactory {
    /** 打开会话；`.so` 缺失/加载失败抛 [RemoteReadException] 且 [RemoteReadError.Unavailable]。 */
    fun open(config: RemoteReadConfig): FfiSessionFacade
}

/** 真实 UniFFI 适配：`ReadSession(ReadConfig)` + `FfiException` 精确映射为 [RemoteReadError]。 */
object UniffiSessionFactory : FfiSessionFactory {
    override fun open(config: RemoteReadConfig): FfiSessionFacade {
        config.validate()?.let { throw RemoteReadException(it) }
        return try {
            UniffiSessionFacade(config)
        } catch (e: RemoteReadException) {
            throw e
        } catch (e: Throwable) {
            throw RemoteReadException(RemoteReadErrorMapper.fromThrowable(e))
        }
    }
}

/** 包装 [ReadSession]；所有阻塞调用由 [FfiReadOnlySource] 放在 IO 线程执行。 */
class UniffiSessionFacade(config: RemoteReadConfig) : FfiSessionFacade {
    private val session: ReadSession = try {
        ReadSession(ReadConfig(config.baseUrl, config.prefix, config.timeoutMs.toUInt(), null, "path"))
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage = try {
        session.fetchCatalog(offset.toUInt(), pageSize.toUInt()).toModel()
    } catch (e: FfiException) {
        throw RemoteReadException(mapFfiException(e))
    }

    override fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile = try {
        session.fetchMedia(itemId, destDir).toModel()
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

/** UniFFI `FfiException` → [RemoteReadError] 的完整映射（7 个变体一一对应）。 */
internal fun mapFfiException(error: FfiException): RemoteReadError = when (error) {
    is FfiException.NotFound -> RemoteReadError.NotFound(error.detail)
    is FfiException.Network -> RemoteReadError.Network(error.detail)
    is FfiException.TimedOut -> RemoteReadError.Timeout("request timed out")
    is FfiException.Cancelled -> RemoteReadError.Cancelled("cancelled")
    is FfiException.Protocol -> RemoteReadError.Protocol(error.detail)
    is FfiException.InvalidConfig -> RemoteReadError.InvalidConfig(error.detail)
    is FfiException.Io -> RemoteReadError.Io(error.detail)
}

private fun CatalogPage.toModel(): RemoteCatalogPage = RemoteCatalogPage(
    headSeq = head.seq.toLong(),
    headId = head.headId,
    commitSha = commitSha,
    treeSha = treeSha,
    entriesTotal = entriesTotal.toInt(),
    itemsTotal = itemsTotal.toInt(),
    offset = offset.toInt(),
    pageSize = pageSize.toInt(),
    items = items.map(ItemSummary::toModel),
    requests = requests.toInt(),
    elapsedMs = elapsedMs.toLong(),
)

private fun ItemSummary.toModel(): RemoteCatalogItem = RemoteCatalogItem(
    id = id,
    title = title,
    kind = kind,
    sourceUrl = sourceUrl,
    itemPath = itemPath,
    itemSha256 = itemSha256,
    itemBytes = itemBytes.toLong(),
    verified = verified,
)

private fun MediaFile.toModel(): RemoteMediaFile = RemoteMediaFile(
    itemId = itemId,
    path = path,
    sha256 = sha256,
    bytes = bytes.toLong(),
    mime = mime,
    verified = verified,
    requests = requests.toInt(),
    elapsedMs = elapsedMs.toLong(),
)

/**
 * Rust FFI 只读数据源适配器。
 *
 * - 所有 FFI 调用切到 [ioDispatcher]（默认 [Dispatchers.IO]），不阻塞主线程；会话内串行。
 * - 优雅降级：`.so` 未注入 / JNA 加载失败 / `UnsatisfiedLinkError` / `LinkageError` 等
 *   统一映射为 [RemoteReadError.Unavailable]（不崩溃，UI 可提示），因此未注入 `.so` 时
 *   仍可编译、跑 JVM 单测并进入页面看到降级提示。
 * - [cancel] 协作式置位取消标志；[close] 释放句柄，均可重复调用。
 */
class FfiReadOnlySource(
    override val config: RemoteReadConfig,
    private val factory: FfiSessionFactory = UniffiSessionFactory,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) : RemoteReadOnlySource {

    private val lock = Any()

    @Volatile
    private var session: FfiSessionFacade? = null

    private fun openSession(): FfiSessionFacade {
        session?.let { return it }
        config.validate()?.let { throw RemoteReadException(it) }
        return synchronized(lock) {
            session ?: try {
                factory.open(config).also { session = it }
            } catch (e: RemoteReadException) {
                throw e
            } catch (e: Throwable) {
                // 会话打开失败（.so 缺失 / JNA 加载 / 原生初始化异常）统一降级为 Unavailable。
                val reason = "${e::class.java.simpleName}: ${e.message ?: ""}".trim()
                throw RemoteReadException(RemoteReadError.Unavailable("failed to open FFI session: $reason"))
            }
        }
    }

    private suspend fun <T> onIo(block: () -> T): T = withContext(ioDispatcher) {
        try {
            block()
        } catch (e: RemoteReadException) {
            throw e
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            throw RemoteReadException(RemoteReadErrorMapper.fromThrowable(e))
        }
    }

    override suspend fun fetchCatalog(offset: Int, pageSize: Int): RemoteCatalogPage = onIo {
        openSession().fetchCatalog(offset, pageSize)
    }

    override suspend fun fetchMedia(itemId: String, destDir: String): RemoteMediaFile = onIo {
        openSession().fetchMedia(itemId, destDir)
    }

    override fun cancel() {
        val current = session ?: return
        runCatching { current.cancel() }
    }

    override fun close() {
        val current = synchronized(lock) {
            val existing = session
            session = null
            existing
        }
        current?.let { runCatching { it.close() } }
    }
}
